//! Client events become gaps: a reconnect or a slow consumer gaps every local
//! subscription, and a reconnect pays the publish debt as markers. A publish
//! that fails on a live link is paid at once, since no reconnect may follow.
//!
//! The client's event callback only sets flags and wakes the watcher, so a
//! burst of events coalesces into one gap per cause, and the callback never
//! waits on a lock the publish path holds.

use std::{
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use async_nats::{Client, Event, HeaderMap, Subscriber};
use bytes::Bytes;
use futures_util::StreamExt as _;
use tokio::sync::Notify;

use af_core::error_code::{Coded as _, Logged};
use af_observability::{metrics::label::bus::GapCause as Cause, producers};

use super::{Tuning, debt::Debt, hub};
use crate::Result;

/// What the event callback has seen since the watcher last looked.
#[derive(Debug)]
pub(super) struct Signals {
    deadline: Duration,
    down: AtomicBool,
    /// Set from a disconnect until the reconnect's markers are paid, so no
    /// frame reaches a subscriber ahead of the gap it is owed.
    blocked: AtomicBool,
    reconnected: AtomicBool,
    /// Disconnects seen, so a payer can tell a later one overtook it.
    disconnects: AtomicU64,
    slow: AtomicBool,
    /// A publish failed while the link was up, so no reconnect will pay it.
    owing: AtomicBool,
    wake: Notify,
    debt: Mutex<Debt>,
}

impl Signals {
    pub(super) fn new(tuning: &Tuning) -> Self {
        Self {
            deadline: tuning.publish_deadline(),
            down: AtomicBool::new(false),
            blocked: AtomicBool::new(false),
            reconnected: AtomicBool::new(false),
            disconnects: AtomicU64::new(0),
            slow: AtomicBool::new(false),
            owing: AtomicBool::new(false),
            wake: Notify::new(),
            debt: Mutex::new(Debt::new(tuning.debt_window(), tuning.debt_subjects_max)),
        }
    }

    fn debt(&self) -> MutexGuard<'_, Debt> {
        // Every critical section leaves the sets whole.
        self.debt.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Fold one client event into the flags; never blocks on I/O.
    pub(super) fn observe(&self, event: &Event, now: Instant) {
        match event {
            Event::Disconnected => {
                // Publishes fail fast from here until the reconnect's markers
                // are paid, so an operator sees why before the gaps arrive.
                let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
                tracing::warn!(event = "bus_disconnected", error_code);
                // Under the debt lock, which lifting the block also takes, so
                // a disconnect that lands while markers are paid is never lost.
                let mut debt = self.debt();
                debt.disconnected(now);
                self.disconnects.fetch_add(1, Ordering::AcqRel);
                self.blocked.store(true, Ordering::Release);
                self.down.store(true, Ordering::Release);
            }
            Event::Connected => {
                if self.down.swap(false, Ordering::AcqRel) {
                    producers::http::bus_reconnected();
                    self.reconnected.store(true, Ordering::Release);
                    self.wake.notify_one();
                }
            }
            Event::SlowConsumer(_) => {
                // The sid is private to the client, so every subscription gaps.
                self.slow.store(true, Ordering::Release);
                self.wake.notify_one();
            }
            Event::LameDuckMode => {
                let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
                tracing::warn!(event = "bus_lame_duck_mode", error_code);
            }
            Event::ClientError(error) => {
                let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
                let reason = error.to_string();
                tracing::warn!(event = "bus_client_error", error_code, reason);
            }
            _ => {}
        }
    }

    /// Everything owed, as `pay` takes it; a test stands in for a payment.
    #[cfg(test)]
    pub(super) fn take_debt(&self) -> super::debt::Owed {
        self.debt().take()
    }

    /// The disconnects seen so far, read before paying a reconnect's markers.
    pub(super) fn disconnects(&self) -> u64 {
        self.disconnects.load(Ordering::Acquire)
    }

    /// Lift the publish block once every marker is paid and no disconnect
    /// landed since `before`; answers whether it lifted. A marker still owed
    /// keeps publishes failing fast, so no frame reaches a subscriber ahead
    /// of the gap it is owed.
    pub(super) fn unblock_if_settled(&self, before: u64) -> bool {
        let debt = self.debt();
        // A disconnect stores `down` under this lock, so a payment that began
        // after one never lifts the block before its reconnect.
        let settled =
            debt.is_settled() && self.disconnects() == before && !self.down.load(Ordering::Acquire);
        if settled {
            self.blocked.store(false, Ordering::Release);
        }
        settled
    }

    /// Whether a publish must fail now rather than queue behind an outage.
    pub(super) fn blocked(&self) -> bool {
        self.blocked.load(Ordering::Acquire)
    }

    /// Remember a publish, or owe its subject a marker when it failed.
    pub(super) fn record(&self, physical: &str, delivered: bool, now: Instant) {
        let mut debt = self.debt();
        if delivered {
            debt.published(physical, now);
            return;
        }
        debt.failed(physical);
        // A blocked client's reconnect pays this. A live one may never
        // reconnect while later frames flow, so the watcher pays it now.
        // Read under the lock that lifting the block takes, so a failure
        // landing as the block lifts is paid by one or the other.
        if !self.blocked() {
            self.owing.store(true, Ordering::Release);
            self.wake.notify_one();
        }
    }

    /// Whether a live-link failure is owed since the last call.
    fn owing(&self) -> bool {
        self.owing.swap(false, Ordering::AcqRel)
    }

    /// Take the causes raised since the last call, in the order they apply.
    pub(super) fn raised(&self) -> Vec<Cause> {
        let mut causes = Vec::new();
        if self.reconnected.swap(false, Ordering::AcqRel) {
            causes.push(Cause::Reconnect);
        }
        if self.slow.swap(false, Ordering::AcqRel) {
            causes.push(Cause::SlowConsumer);
        }
        causes
    }
}

/// Tell every reader and return how many were told.
pub(super) fn gap(channels: &hub::Channels, cause: Cause) -> usize {
    let subscriptions = channels.gap_all();
    producers::bus::gaps(cause, u64::try_from(subscriptions).unwrap_or(u64::MAX));
    let cause_label = cause.as_str();
    let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
    {
        let (event, cause) = (&"bus_gap_sent", &cause_label);
        tracing::warn!(event, error_code, cause, subscriptions);
    };
    subscriptions
}

fn marker() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(hub::GAP_HEADER, hub::GAP_VALUE);
    headers
}

async fn mark(
    client: &Client,
    physical: String,
    headers: HeaderMap,
    deadline: Duration,
) -> Result<()> {
    let publish = client.publish_with_headers(physical, headers, Bytes::new());
    tokio::time::timeout(deadline, publish).await??;
    Ok(())
}

/// Send each owed marker once; what fails stays owed for the next reconnect.
pub(super) async fn pay(client: &Client, signals: &Signals, everyone: &str) -> usize {
    let owed = signals.debt().take();
    let headers = marker();
    let mut paid = 0;
    let mut failed = 0_usize;
    let mut last_failure = None;
    let mut interrupted = false;
    for subject in owed.subjects {
        if interrupted {
            signals.debt().failed(&subject);
            failed += 1;
            continue;
        }
        match mark(client, subject.clone(), headers.clone(), signals.deadline).await {
            Ok(()) => paid += 1,
            Err(failure) => {
                mark_failed(&failure);
                signals.debt().failed(&subject);
                failed += 1;
                last_failure = Some(failure);
                interrupted = true;
            }
        }
    }
    if owed.everyone {
        match mark(client, everyone.to_owned(), headers, signals.deadline).await {
            Ok(()) => paid += 1,
            Err(failure) => {
                mark_failed(&failure);
                signals.debt().everyone();
                failed += 1;
                last_failure = Some(failure);
            }
        }
    }
    if paid > 0 {
        tracing::info!(event = "bus_gap_marked", markers = paid);
    }
    if let Some(failure) = last_failure {
        let Logged { error_code, reason } = failure.logged();
        {
            let (event, message) = (
                &"bus_gap_marks_owed",
                format_args!("markers stay owed for the next reconnect"),
            );
            tracing::warn!(message, event, error_code, reason, failed);
        };
    }
    paid
}

/// One marker that would not publish, at `debug`: a reconnect can owe
/// thousands, and the pass logs one `warn` with the count.
fn mark_failed(failure: &crate::Error) {
    let Logged { error_code, reason } = failure.logged();
    tracing::debug!(event = "bus_gap_mark_failed", error_code, reason);
}

/// Pay what is owed and lift the block if nothing overtook it; answers when
/// to try again, or `None` once settled or while the link is down, whose
/// reconnect pays instead.
async fn settle(
    client: &Client,
    signals: &Signals,
    everyone: &str,
) -> Option<tokio::time::Instant> {
    if signals.down.load(Ordering::Acquire) {
        return None;
    }
    let before = signals.disconnects();
    pay(client, signals, everyone).await;
    (!signals.unblock_if_settled(before)).then(|| tokio::time::Instant::now() + signals.deadline)
}

/// Turn raised causes into gaps and markers until the adapter shuts down.
pub(super) async fn watch(
    client: Client,
    channels: Arc<hub::Channels>,
    signals: Arc<Signals>,
    mut everyone: Subscriber,
    everyone_subject: String,
) {
    let mut retry: Option<tokio::time::Instant> = None;
    loop {
        tokio::select! {
            () = signals.wake.notified() => {
                for cause in signals.raised() {
                    gap(&channels, cause);
                    if cause == Cause::Reconnect {
                        retry = settle(&client, &signals, &everyone_subject).await;
                    }
                }
                // A scheduled retry pays it with the rest.
                if signals.owing() && retry.is_none() {
                    retry = settle(&client, &signals, &everyone_subject).await;
                }
            }
            () = crate::sleep_until_some(retry) => {
                retry = settle(&client, &signals, &everyone_subject).await;
            }
            next = everyone.next() => {
                if next.is_some() {
                    gap(&channels, Cause::PublishDebt);
                } else {
                    // Without the broadcast no hub hears a debt overflow, and
                    // a later reconnect is never gapped: say so before stopping.
                    let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
                    tracing::warn!(event = "bus_gap_watcher_stopped", error_code);
                    return;
                }
            }
        }
    }
}
