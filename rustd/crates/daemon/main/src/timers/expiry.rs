//! Run-only expiry-reaper pre-probe and sweep logic for `DaemonTimerHandler`.

use std::collections::BTreeSet;

use af_core::id::Uuid7;
use afd_cron::TimerOutcome;
use afd_fleet::run::Runs;
use afd_runner::ExpirySnapshot;

use super::{DaemonTimerHandler, SYSTEM_RETRY_BACKOFF, next_system_outcome, warn_timer_err};

/// Decision from the lightweight run-only pre-probe before running the reap sweeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RunProbe {
    /// No active unsettled run is due yet; park (`None`) or reschedule directly (`Some`).
    SkipReap(Option<jiff::Timestamp>),
    /// At least one active run is due (or the probe failed) and reaping must run.
    Reap { probe_failed: bool },
}

impl RunProbe {
    pub(super) fn from_result(result: Result<&ExpirySnapshot, &afd_fleet::Error>) -> Self {
        match result {
            Ok(snapshot) if !snapshot.is_due() => Self::SkipReap(snapshot.earliest),
            Ok(_) => Self::Reap {
                probe_failed: false,
            },
            Err(error) => {
                warn_timer_err("timer_run_next_expiry_failed", error);
                Self::Reap { probe_failed: true }
            }
        }
    }
}

/// Outcome of reading the earliest pending run expiry from `loops.runs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExpiryProbe {
    /// Successfully probed `loops.runs`; holds the earliest expiry if any active run exists.
    Next(Option<jiff::Timestamp>),
    /// The probe query failed (already logged with its error code).
    Failed,
}

impl DaemonTimerHandler {
    pub(super) async fn handle_expiry_reaper(&self) -> TimerOutcome {
        let pre_probe = RunProbe::from_result(self.runs.next_reap_expiry().await.as_ref());
        let probe_failed = match pre_probe {
            RunProbe::SkipReap(next_expiry) => {
                return next_system_outcome(af_core::clock::now(), next_expiry, false);
            }
            RunProbe::Reap { probe_failed } => probe_failed,
        };

        let mut wake_fleets = BTreeSet::new();
        let conn_err = match self
            .runners
            .reap_expired_connections(afd_billing::RUN_NANOS_PER_SEC)
            .await
        {
            Ok(outcome) => {
                wake_fleets.extend(outcome.fleets);
                false
            }
            Err(error) => {
                warn_timer_err("timer_connection_expiry_reaper_failed", &error);
                true
            }
        };
        let run_err = match self.runs.reap_expired_runs().await {
            Ok(fleets) => {
                wake_fleets.extend(fleets);
                false
            }
            Err(error) => {
                warn_timer_err("timer_expiry_reaper_failed", &error);
                true
            }
        };
        let had_error = probe_failed || conn_err || run_err;
        self.wake_reaped_fleets(wake_fleets).await;
        let now = af_core::clock::now();
        match earliest_run_expiry(&self.runs).await {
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

pub(super) async fn earliest_run_expiry(runs: &Runs) -> ExpiryProbe {
    match runs.next_reap_expiry().await {
        Ok(snapshot) => ExpiryProbe::Next(snapshot.earliest),
        Err(error) => {
            warn_timer_err("timer_run_next_expiry_failed", &error);
            ExpiryProbe::Failed
        }
    }
}
