//! Expiry-reaper pre-probe and selective sweep logic for `DaemonTimerHandler`.

use std::collections::BTreeSet;

use af_core::id::Uuid7;
use afd_cron::TimerOutcome;
use afd_fleet::run::Runs;
use afd_runner::{ExpirySnapshot, Runners};

use super::{DaemonTimerHandler, SYSTEM_RETRY_BACKOFF, next_system_outcome, warn_timer_err};

/// Outcome of reading one expiry table (`runner.connections` or `loops.runs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SideProbe {
    /// Query succeeded with the earliest expiry and Postgres `statement_timestamp()`.
    Ready(ExpirySnapshot),
    /// Query failed (already logged with its error code).
    Failed,
}

impl SideProbe {
    pub(super) fn needs_reap(self) -> bool {
        match self {
            Self::Ready(snapshot) => snapshot.is_due(),
            // Probe failure never suppresses reaping.
            Self::Failed => true,
        }
    }
}

/// Decision from the lightweight pre-probe before running either heavy reap CTE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PreProbeDecision {
    /// Both probes succeeded and neither side is due; reschedule or fire directly.
    SkipReap(Option<jiff::Timestamp>),
    /// At least one side is due or failed its probe and must run its reap sweep.
    Reap,
}

/// Combined pre-probe snapshot across host connections and active unsettled runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ExpiryWindow {
    pub(super) connections: SideProbe,
    pub(super) runs: SideProbe,
}

impl ExpiryWindow {
    /// When both probes succeeded and neither side is due, returns [`PreProbeDecision::SkipReap`]
    /// with the next reschedule instant so both reap CTEs and the post-reap probe are skipped.
    pub(super) fn decision(self) -> PreProbeDecision {
        match (self.connections, self.runs) {
            (SideProbe::Ready(conn), SideProbe::Ready(run)) if !conn.is_due() && !run.is_due() => {
                PreProbeDecision::SkipReap(min_optional_timestamp(conn.earliest, run.earliest))
            }
            _ => PreProbeDecision::Reap,
        }
    }

    pub(super) const fn has_failure(self) -> bool {
        matches!(self.connections, SideProbe::Failed) || matches!(self.runs, SideProbe::Failed)
    }

    pub(super) fn into_probe(self) -> ExpiryProbe {
        match (self.connections, self.runs) {
            (SideProbe::Ready(conn), SideProbe::Ready(run)) => {
                ExpiryProbe::Next(min_optional_timestamp(conn.earliest, run.earliest))
            }
            _ => ExpiryProbe::Failed,
        }
    }
}

/// Outcome of reading the earliest pending heartbeat/run expiry across runner and run tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExpiryProbe {
    /// Successfully probed both tables; holds the earliest expiry if any exists.
    Next(Option<jiff::Timestamp>),
    /// One of the probe queries failed (already logged with its error code).
    Failed,
}

impl DaemonTimerHandler {
    pub(super) async fn handle_expiry_reaper(&self) -> TimerOutcome {
        let pre_probe = probe_expiry_window(&self.runners, &self.runs).await;
        if let PreProbeDecision::SkipReap(next_expiry) = pre_probe.decision() {
            return next_system_outcome(af_core::clock::now(), next_expiry, false);
        }

        let mut wake_fleets = BTreeSet::new();
        let (connections_reaped, conn_err) = if pre_probe.connections.needs_reap() {
            match self
                .runners
                .reap_expired_connections(afd_billing::RUN_NANOS_PER_SEC)
                .await
            {
                Ok(outcome) => {
                    wake_fleets.extend(outcome.fleets);
                    (outcome.connections_reaped, false)
                }
                Err(error) => {
                    warn_timer_err("timer_connection_expiry_reaper_failed", &error);
                    (0, true)
                }
            }
        } else {
            (0, false)
        };
        // Closing expired connections can expose active runs on those connections
        // to `reap_expired_runs`, so sweep runs whenever connections were closed.
        let run_err = if pre_probe.runs.needs_reap() || connections_reaped > 0 {
            match self.runs.reap_expired_runs().await {
                Ok(fleets) => {
                    wake_fleets.extend(fleets);
                    false
                }
                Err(error) => {
                    warn_timer_err("timer_expiry_reaper_failed", &error);
                    true
                }
            }
        } else {
            false
        };
        let had_error = pre_probe.has_failure() || conn_err || run_err;
        self.wake_reaped_fleets(wake_fleets).await;
        let now = af_core::clock::now();
        match earliest_connection_expiry(&self.runners, &self.runs).await {
            ExpiryProbe::Next(next_expiry) => next_system_outcome(now, next_expiry, had_error),
            ExpiryProbe::Failed => {
                TimerOutcome::RescheduleAt(af_core::clock::after(now, SYSTEM_RETRY_BACKOFF))
            }
        }
    }

    async fn wake_reaped_fleets(&self, wake_fleets: BTreeSet<Uuid7>) {
        let wake_gateway = !wake_fleets.is_empty();
        for fleet_id in wake_fleets {
            afd_bus::wake::publish(&self.bus, fleet_id).await;
        }
        if wake_gateway {
            self.gateway.recheck();
        }
    }
}

pub(super) fn min_optional_timestamp(
    a: Option<jiff::Timestamp>,
    b: Option<jiff::Timestamp>,
) -> Option<jiff::Timestamp> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

async fn probe_expiry_window(runners: &Runners, runs: &Runs) -> ExpiryWindow {
    let connections = match runners.next_connection_expiry().await {
        Ok(snapshot) => SideProbe::Ready(snapshot),
        Err(error) => {
            warn_timer_err("timer_connection_next_expiry_failed", &error);
            SideProbe::Failed
        }
    };
    let runs = match runs.next_reap_expiry().await {
        Ok(snapshot) => SideProbe::Ready(snapshot),
        Err(error) => {
            warn_timer_err("timer_run_next_expiry_failed", &error);
            SideProbe::Failed
        }
    };
    ExpiryWindow { connections, runs }
}

pub(super) async fn earliest_connection_expiry(runners: &Runners, runs: &Runs) -> ExpiryProbe {
    probe_expiry_window(runners, runs).await.into_probe()
}
