//! Connection departure liveness: earliest-deadline heartbeat reaping across normal
//! disconnects, immediate runner reconnect supersedes, and replica drains, plus
//! immediate wake of parked chats when a runner goes silent.

use std::time::Duration;

use af_core::{
    clock,
    error_code::{Coded as _, Logged},
    id::Uuid7,
};
use af_crypto::entropy::Entropy;
use afd_cron::{TimerStore, TimerType};
use jiff::Timestamp;
use tokio::time::Instant;

use super::{ConnectionHandle, cache::RunCache};
use crate::{Gateway, Operation, Result, scheduler};

/// Upper bound on the durable `expiry_reaper` handoff write when a replica is draining.
// not a limit: past it, another replica takes the runs over at their expiry
const DRAIN_HANDOFF_TIMEOUT: Duration = Duration::from_secs(2);

/// Called once the connection's jobs have stopped, so no renewal can still
/// move the deadlines `cache` holds.
///
/// - **Draining replica:** arms/advances the durable PostgreSQL `expiry_reaper` timer
///   at `first_lapse` so a surviving replica reaps any abandoned runs without waiting
///   for another boot.
/// - **Superseded runner connection:** skips the offline silence timer (a successor
///   owns the runner), but keeps the earliest-lapse reaper active both locally and in
///   PostgreSQL in case the restarted runner sent `running = []`.
/// - **Normal departure:** runs earliest-lapse reaping and the offline silence visit;
///   when `record_silence` marks the runner offline, publishes `Subject::ThreadWake`
///   for every parked fleet and triggers `wake.recheck()` immediately.
pub(crate) fn depart(gateway: &Gateway, handle: &ConnectionHandle, cache: &RunCache) {
    let dependencies = &gateway.inner.dependencies;
    let conn_heartbeat_expiry = *handle.heartbeat_expires_at.lock();
    let first_expiry = match (
        cache.first_lapse(dependencies.wall_clock.now()),
        conn_heartbeat_expiry,
    ) {
        (Some(run_expiry), Some(conn_expiry)) => Some(run_expiry.min(conn_expiry)),
        (run_expiry, conn_expiry) => run_expiry.or(conn_expiry),
    };
    let lapse = first_expiry.map(|at| scheduler::deadline(dependencies, at));
    if handle.drain.is_cancelled() {
        spawn_drain_handoff(gateway, first_expiry);
        return;
    }
    if handle.is_superseded() {
        spawn_superseded_departure(gateway, first_expiry, lapse);
        return;
    }
    spawn_normal_departure(gateway, handle.runner.clone(), first_expiry, lapse);
}

fn spawn_drain_handoff(gateway: &Gateway, first_expiry: Option<Timestamp>) {
    let Some(at) = first_expiry else {
        return;
    };
    let owner = gateway.clone();
    gateway.inner.tasks.spawn(async move {
        if tokio::time::timeout(DRAIN_HANDOFF_TIMEOUT, arm_expiry_reaper(&owner, at))
            .await
            .is_err()
        {
            let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
            tracing::warn!(event = "expiry_reaper_drain_handoff_timed_out", error_code);
        }
    });
}

fn spawn_superseded_departure(
    gateway: &Gateway,
    first_expiry: Option<Timestamp>,
    lapse: Option<Instant>,
) {
    let (Some(at), Some(deadline)) = (first_expiry, lapse) else {
        return;
    };
    let draining = gateway.inner.registry.draining();
    let owner = gateway.clone();
    gateway.inner.tasks.spawn(async move {
        let scheduled = async {
            tokio::join!(
                arm_expiry_reaper(&owner, at),
                lapsed(&owner, Some(deadline))
            );
        };
        tokio::select! {
            biased;
            () = draining.cancelled() => {}
            () = scheduled => {}
        }
    });
}

fn spawn_normal_departure(
    gateway: &Gateway,
    runner: Uuid7,
    first_expiry: Option<Timestamp>,
    lapse: Option<Instant>,
) {
    let draining = gateway.inner.registry.draining();
    let owner = gateway.clone();
    gateway.inner.tasks.spawn(async move {
        let arm = async {
            if let Some(at) = first_expiry {
                arm_expiry_reaper(&owner, at).await;
            }
        };
        let scheduled = async {
            tokio::join!(arm, lapsed(&owner, lapse), silent(&owner, &runner));
        };
        tokio::select! {
            biased;
            () = draining.cancelled() => {}
            () = scheduled => {}
        }
    });
}

async fn arm_expiry_reaper(gateway: &Gateway, at: Timestamp) {
    let dependencies = &gateway.inner.dependencies;
    let store = TimerStore::new(
        dependencies.database.clone(),
        dependencies.bus.clone(),
        Entropy::new(),
    );
    if let Err(error) = store.ensure_system_timer(TimerType::ExpiryReaper, at).await {
        let Logged { error_code, reason } = error.logged();
        let event = "gateway_expiry_reaper_arm_failed";
        tracing::warn!(event, error_code, reason);
    }
}

async fn lapsed(gateway: &Gateway, lapse: Option<Instant>) {
    if let Some(deadline) = lapse {
        scheduler::recheck_at(&gateway.inner.dependencies.wake, deadline).await;
    }
}

async fn silent(gateway: &Gateway, runner: &Uuid7) {
    if let Err(error) = visit(gateway, runner).await {
        Gateway::observe(&error, Operation::Heartbeat);
    }
}

/// The beat is read now and the visit compares against it, so a beat that
/// lands in between leaves the runner untouched. When the runner is recorded
/// offline, every parked fleet on that runner is woken immediately (`M266_001` §4).
pub(crate) async fn visit(gateway: &Gateway, runner: &Uuid7) -> Result<()> {
    let dependencies = &gateway.inner.dependencies;
    let Some(seen) = dependencies.runners.last_seen(runner).await? else {
        return Ok(());
    };
    let offline = clock::after(seen, dependencies.runners.offline_after());
    tokio::time::sleep_until(scheduler::deadline(dependencies, offline)).await;
    let outcome = dependencies
        .runners
        .record_silence(runner, seen, dependencies.wall_clock.now())
        .await?;
    if outcome.recorded_offline {
        for fleet_id in &outcome.parked_fleets {
            let subject = afd_bus::Subject::LaneReady;
            let result = dependencies.bus.publish(&subject, fleet_id.as_str()).await;
            afd_bus::observe_notification(&subject, result);
        }
        dependencies.wake.recheck();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
