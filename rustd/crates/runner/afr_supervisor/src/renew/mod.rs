//! Per-attempt host-heartbeat self-fence watchdog and mid-run `Up::UsageReport` streamer.
//!
//! Host-connection heartbeats (`Up::Heartbeat`) extend the shared heartbeat for
//! all active runs. This task watches that shared heartbeat deadline (stopping the
//! local sandbox at `heartbeat_expires_at - EXPIRY_MARGIN` before daemon reap) and
//! streams every completed model call's usage lines via `Up::UsageReport`.

use std::{sync::Arc, time::Duration};

use af_core::clock::Clock;
use af_core::error_code::{self, RUN_CANCELLED};
use af_core::id::Uuid7;
use af_core::timing::{HEARTBEAT_SELF_FENCE_MARGIN, MAX_RUN_SECONDS};
use af_wire::report::FailureClass;
use afr_agent::Meter;
use jiff::Timestamp;
use tokio::time::Instant;

use crate::client::ControlPlane;
use crate::error::Error;

/// Leave time for an uncooperative engine, process-group termination and reaping before
/// the daemon may hand the expired run to another runner.
pub(crate) const EXPIRY_MARGIN: Duration = afr_tools::ENGINE_STOP_GRACE
    .saturating_add(af_guest_wire::timing::KILL_GRACE)
    .saturating_add(Duration::from_secs(2));

const _: () = assert!(
    EXPIRY_MARGIN.as_nanos() == HEARTBEAT_SELF_FENCE_MARGIN.as_nanos(),
    "runner self-fence margin must match af_core::timing::HEARTBEAT_SELF_FENCE_MARGIN"
);

const _: () = assert!(
    EXPIRY_MARGIN.as_nanos() + af_core::timing::STREAM_ANSWER_TIMEOUT.as_nanos()
        < af_core::timing::RENEWAL_WINDOW.as_nanos(),
    "recovery must leave a complete heartbeat answer and physical cleanup window"
);

/// Retry delay after a transient `Up::UsageReport` failure while unrecorded lines wait.
const USAGE_RETRY_BACKOFF: Duration = Duration::from_secs(1);

/// The longest one grant can be: the longest run lifetime a daemon may be
/// configured with.
const LONGEST_GRANT: Duration = Duration::from_secs(MAX_RUN_SECONDS);
const EVENT_RENEWED: &str = "run_renewed";
const EVENT_TERMINATED: &str = "run_terminated_by_renewal";
const EVENT_EXPIRED: &str = "run_timed_out";

/// Guards one live attempt's self-fence deadline and streams its completed model usage.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Renewal<'a> {
    plane: &'a ControlPlane,
    run_id: &'a Uuid7,
    fencing_token: u64,
    expires_at: Timestamp,
    clock: &'a dyn Clock,
    meter: &'a Arc<Meter>,
}

impl<'a> Renewal<'a> {
    /// Creates the heartbeat watchdog and usage streamer for `run_id`.
    pub(crate) const fn new(
        plane: &'a ControlPlane,
        run_id: &'a Uuid7,
        fencing_token: u64,
        expires_at: Timestamp,
        clock: &'a dyn Clock,
        meter: &'a Arc<Meter>,
    ) -> Self {
        Self {
            plane,
            run_id,
            fencing_token,
            expires_at,
            clock,
            meter,
        }
    }

    /// Watches host-heartbeat extensions, streams model usage completions via
    /// `Up::UsageReport`, and self-fences locally before daemon reap.
    pub(crate) async fn keep(self) -> FailureClass {
        let mut registration = match self
            .plane
            .stream
            .renewing
            .register(self.run_id, self.deadline(self.expires_at))
        {
            Ok(registration) => registration,
            Err(error) => return self.terminated(&error),
        };
        let existing = *registration.updates.borrow_and_update();
        if let Some(existing) = existing
            && let Some(class) = self.apply_update(&registration.lifetime, existing)
        {
            return class;
        }
        let mut usage_retry: Option<Instant> = None;
        loop {
            let deadline = registration.lifetime.deadline();
            let mut notified = std::pin::pin!(self.meter.notified());
            if notified.as_mut().enable() {
                notified.set(self.meter.notified());
                notified.as_mut().enable();
            }
            let pending_usage = self.meter.backlog() > 0 && usage_retry.is_none();
            if pending_usage {
                match self.flush_usage(&mut registration).await {
                    UsageFlush::Acked => continue,
                    UsageFlush::RetryLater => {
                        usage_retry = Some(Instant::now() + USAGE_RETRY_BACKOFF);
                    }
                    UsageFlush::Stop(class) => return class,
                }
            }
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(deadline) => return self.expired(),
                changed = registration.updates.changed() => {
                    if changed.is_err() { return self.expired(); }
                    let update = *registration.updates.borrow_and_update();
                    if let Some(update) = update
                        && let Some(class) = self.apply_update(&registration.lifetime, update)
                    {
                        return class;
                    }
                }
                () = &mut notified => {
                    usage_retry = None;
                }
                () = async {
                    match usage_retry {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => {
                    usage_retry = None;
                }
            }
        }
    }

    fn apply_update(
        &self,
        lifetime: &crate::uplink::renewals::Lifetime,
        update: crate::uplink::renewals::Renewed,
    ) -> Option<FailureClass> {
        match update {
            crate::uplink::renewals::Renewed::HeartbeatExtended(heartbeat_expires_at) => {
                lifetime.extend(self.deadline(heartbeat_expires_at));
                let run_id = self.run_id.as_str();
                tracing::debug!(event = EVENT_RENEWED, run_id);
                None
            }
            crate::uplink::renewals::Renewed::Refused(code) => {
                let error = crate::error::ErrorKind::StreamRefused {
                    code,
                    retryable: false,
                }
                .into();
                Some(self.terminated(&error))
            }
        }
    }

    async fn flush_usage(
        &self,
        registration: &mut crate::uplink::renewals::Registration,
    ) -> UsageFlush {
        let lines = self.meter.unrecorded();
        let Some(seq) = lines.0.iter().map(|line| line.seq).max() else {
            return UsageFlush::Acked;
        };
        let before_backlog = self.meter.backlog();
        let send = self
            .plane
            .usage_report(self.run_id, self.fencing_token, seq, lines);
        tokio::pin!(send);
        let outcome = loop {
            let deadline = registration.lifetime.deadline();
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(deadline) => return UsageFlush::Stop(self.expired()),
                changed = registration.updates.changed() => {
                    if changed.is_err() {
                        return UsageFlush::Stop(self.expired());
                    }
                    let update = *registration.updates.borrow_and_update();
                    if let Some(update) = update
                        && let Some(class) = self.apply_update(&registration.lifetime, update)
                    {
                        return UsageFlush::Stop(class);
                    }
                }
                outcome = &mut send => break outcome,
            }
        };
        match outcome {
            Ok(ack) => {
                if let Some(recorded) = ack.recorded_through {
                    self.meter.recorded_through(recorded);
                }
                if self.meter.backlog() < before_backlog {
                    UsageFlush::Acked
                } else {
                    UsageFlush::RetryLater
                }
            }
            Err(error) if error.is_retryable() => {
                let error_code = error.code().as_str();
                let run_id = self.run_id.as_str();
                tracing::warn!(event = "usage_report_retry", error_code, run_id);
                UsageFlush::RetryLater
            }
            Err(error) => UsageFlush::Stop(self.terminated(&error)),
        }
    }

    /// When to self-fence locally for a host heartbeat expiring at `expires_at`.
    fn deadline(&self, expires_at: Timestamp) -> Instant {
        let left = af_core::clock::elapsed(self.clock.now(), expires_at).min(LONGEST_GRANT);
        Instant::now() + left.saturating_sub(EXPIRY_MARGIN)
    }

    fn terminated(&self, refusal: &Error) -> FailureClass {
        let code = refusal.code().as_str();
        let run_id = self.run_id.as_str();
        let event = EVENT_TERMINATED;
        {
            let (error_code, message) = (&code, format_args!("the daemon ended the run"));
            tracing::warn!(message, error_code, run_id, event);
        };
        if refusal.refusal_code() == Some(RUN_CANCELLED) {
            self.plane.stream.running.cancel(self.run_id, true);
        }
        FailureClass::RenewalTerminate
    }

    fn expired(&self) -> FailureClass {
        let code = error_code::RUN_LOST.as_str();
        let run_id = self.run_id.as_str();
        let event = EVENT_EXPIRED;
        {
            let (error_code, message) = (
                &code,
                format_args!("the host heartbeat self-fence elapsed before a heartbeat ack landed"),
            );
            tracing::warn!(message, error_code, run_id, event);
        };
        FailureClass::RenewalTerminate
    }
}

enum UsageFlush {
    Acked,
    RetryLater,
    Stop(FailureClass),
}

#[cfg(test)]
mod tests;
