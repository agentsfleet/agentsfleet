//! Automatic quarantine is independent of operator intent and run expiry.

use af_core::{clock, id::Uuid7};
use afd_api_wire::{admin::RunnerEventType, operator::CordonReason};
use afd_runner::capacity::authority::{Authority, Decision};
use afd_runner::timing::RUNNER_OFFLINE_AFTER;

use super::{Fixture, enrolment, refusal::Refusal};
mod offline;
mod return_health;

async fn connected(fixture: &mut Fixture) -> Authority {
    let enrolled = fixture
        .runners
        .register(&enrolment(), "checkpoint-cordon-test", clock::now())
        .await
        .expect("enrolment");
    fixture.enrolled.push(enrolled.runner_id.clone());
    fixture.host_reported(&enrolled.runner_id).await;
    let owner = match fixture
        .runners
        .acquire_connection(
            &enrolled.runner_id,
            enrolled.token.digest().clone(),
            None,
            clock::now(),
        )
        .await
        .expect("opening")
    {
        Decision::Allowed(owner) => Some(owner),
        Decision::Refused(_) => None,
    };
    owner.expect("a fresh host acquires its connection")
}

async fn silence(fixture: &Fixture, runner: &Uuid7) {
    sqlx::query(
        "UPDATE runner.runners SET last_seen_at = clock_timestamp() - $2::interval WHERE id = $1",
    )
    .bind(runner)
    .bind(RUNNER_OFFLINE_AFTER.saturating_mul(2))
    .execute(&mut *fixture.database.acquire().await.expect("connection"))
    .await
    .expect("age heartbeat");
}

/// A silent host, cordoned for missed heartbeats. No sweep writes this any
/// more (Indy, Nov 21, 2026); the connection-end visit does, and `offline.rs`
/// proves it, so the fixture writes the cordon itself and these tests prove
/// only the heartbeat's lift.
async fn quarantined(fixture: &Fixture, runner: &Uuid7) {
    silence(fixture, runner).await;
    sqlx::query(
        "UPDATE runner.runners SET cordon_reason = $2, cordoned_at = clock_timestamp() \
         WHERE id = $1",
    )
    .bind(runner)
    .bind(CordonReason::MissedHeartbeats.as_str())
    .execute(&mut *fixture.database.acquire().await.expect("connection"))
    .await
    .expect("cordon the silent host");
}

async fn beat(fixture: &Fixture, owner: &Authority) {
    assert!(matches!(
        fixture
            .runners
            .heartbeat_connected(owner, &afd_runner::NO_REPORT, None, clock::now())
            .await
            .expect("heartbeat"),
        Decision::Allowed(_)
    ));
}

async fn prove_elapsed(fixture: &Fixture, runner: &Uuid7) {
    // Advance only the proof's start; last_seen remains a current proved beat.
    sqlx::query("UPDATE runner.runners SET cordon_healthy_since_at = clock_timestamp() - $2::interval WHERE id = $1")
        .bind(runner).bind(afd_runner::timing::UNCORDON_AFTER + std::time::Duration::from_secs(1))
        .execute(&mut *fixture.database.acquire().await.expect("connection")).await.expect("age proof");
}

#[tokio::test]
#[ignore = "needs live Postgres: make test-integration-rustd"]
async fn test_automatic_lift_requires_continuous_valid_beats() {
    let mut fixture = Fixture::isolated().await;
    let owner = connected(&mut fixture).await;
    quarantined(&fixture, owner.runner()).await;
    beat(&fixture, &owner).await;
    assert!(
        fixture
            .runners
            .platform()
            .runner_detail(owner.runner())
            .await
            .expect("detail")
            .item()
            .cordon()
            .is_some()
    );
    prove_elapsed(&fixture, owner.runner()).await;
    let capture = af_core::test_util::trace::Capture::install();
    beat(&fixture, &owner).await;
    let lifted = capture.only("runner_cordon_lifted");
    assert_eq!(lifted.field("runner_id"), Some(owner.runner().as_str()));
    assert_eq!(
        lifted.field("reason"),
        Some(CordonReason::MissedHeartbeats.as_str())
    );
    drop(capture);
    assert!(
        fixture
            .runners
            .platform()
            .runner_detail(owner.runner())
            .await
            .expect("detail")
            .item()
            .cordon()
            .is_none()
    );
    beat(&fixture, &owner).await;
    assert_eq!(
        fixture
            .history(owner.runner())
            .await
            .iter()
            .filter(|event| event.event_type == RunnerEventType::RunnerUncordoned)
            .count(),
        1
    );
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live Postgres: make test-integration-rustd"]
async fn missed_cadence_resets_an_old_healthy_proof() {
    let mut fixture = Fixture::isolated().await;
    let owner = connected(&mut fixture).await;
    quarantined(&fixture, owner.runner()).await;
    beat(&fixture, &owner).await;
    prove_elapsed(&fixture, owner.runner()).await;
    sqlx::query(
        "UPDATE runner.runners SET last_seen_at = clock_timestamp() - $2::interval WHERE id = $1",
    )
    .bind(owner.runner())
    .bind(afd_runner::timing::HEARTBEAT_INTERVAL.saturating_mul(2))
    .execute(&mut *fixture.database.acquire().await.expect("connection"))
    .await
    .expect("missed beat");
    beat(&fixture, &owner).await;
    assert!(
        fixture
            .runners
            .platform()
            .runner_detail(owner.runner())
            .await
            .expect("detail")
            .item()
            .cordon()
            .is_some()
    );
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live Postgres: make test-integration-rustd"]
async fn unproved_liveness_resets_health_and_never_lifts() {
    let mut fixture = Fixture::isolated().await;
    let owner = connected(&mut fixture).await;
    quarantined(&fixture, owner.runner()).await;
    beat(&fixture, &owner).await;
    prove_elapsed(&fixture, owner.runner()).await;
    fixture
        .runners
        .heartbeat(owner.runner(), &afd_runner::NO_REPORT, None, clock::now())
        .await
        .expect("legacy liveness");
    assert_proof_reset(&fixture, owner.runner()).await;
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live Postgres: make test-integration-rustd"]
async fn a_failed_lift_can_record_liveness_without_proving_healthy_return() {
    let mut fixture = Fixture::isolated().await;
    let owner = connected(&mut fixture).await;
    let runner = owner.runner();
    quarantined(&fixture, runner).await;
    beat(&fixture, &owner).await;
    prove_elapsed(&fixture, runner).await;
    let refusal = Refusal::install(
        &fixture.lane.url(),
        "runner.runners",
        "lift",
        runner.as_str(),
        &format!("NEW.id = '{runner}'::uuid AND OLD.cordon_reason IS NOT NULL AND NEW.cordon_reason IS NULL"),
        "RAISE EXCEPTION 'fixture refuses lift'",
    )
    .await
    .expect("refusal trigger");
    beat(&fixture, &owner).await;
    assert_proof_reset(&fixture, runner).await;
    assert!(
        fixture
            .history(runner)
            .await
            .iter()
            .all(|event| event.event_type != RunnerEventType::RunnerUncordoned)
    );
    drop(refusal);
    beat(&fixture, &owner).await;
    prove_elapsed(&fixture, runner).await;
    beat(&fixture, &owner).await;
    assert_eq!(
        fixture
            .history(runner)
            .await
            .iter()
            .filter(|event| event.event_type == RunnerEventType::RunnerUncordoned)
            .count(),
        1
    );
    fixture.cleanup().await;
}

async fn assert_proof_reset(fixture: &Fixture, runner: &Uuid7) {
    let started: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT cordon_healthy_since_at FROM runner.runners WHERE id = $1")
            .bind(runner)
            .fetch_one(&mut *fixture.database.acquire().await.expect("connection"))
            .await
            .expect("proof");
    assert!(started.is_none());
    assert!(
        fixture
            .runners
            .platform()
            .runner_detail(runner)
            .await
            .expect("detail")
            .item()
            .cordon()
            .is_some()
    );
}
