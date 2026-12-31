//! A writer reservation alone does not give the runner a claim on a run.

use super::{AssignedRun, Encoder, Instant, STREAM_ANSWER_TIMEOUT, StreamKind};
use crate::{fixture, test_util::RunnerConnection};
use af_core::clock;
use afd_db::{
    config::DbRole,
    test_util::{TestDatabase, mint_id},
};

type TestResult = crate::Result<(), Box<dyn std::error::Error + Send + Sync>>;

// Value: protects=credits and counters stay intact when the ledger has no claim;
// fails_when=the writer accepts a frame after the durable assignment is gone;
// seam=the actual writer reservation, host authority and database handoff.
#[tokio::test]
async fn a_missing_claim_cannot_consume_a_writer_credit() -> TestResult {
    let lane = TestDatabase::shared();
    let db = lane.open(DbRole::Api, &[]).await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    let (bus, _server) = afd_bus::test_util::detached()?;
    let gateway = fixture::gateway(db.clone(), bus, afd_bus::wake::Wake::default())?;
    let enrolled = gateway
        .inner
        .dependencies
        .runners
        .register(
            &fixture::registration(),
            "fixture:platform-operator",
            clock::now(),
        )
        .await?;
    let runner = &enrolled.runner_id;
    let connection =
        RunnerConnection::open(&gateway, runner.clone(), enrolled.token.digest().clone(), 1)
            .await?;
    let services = connection.services();
    let assigned = AssignedRun {
        run_id: mint_id(),
        expires_at: clock::now(),
        target: None,
        reported: None,
    };
    let mut encoder = Encoder::new(&gateway.inner.output_budget, StreamKind::Work);
    encoder.frame(&assigned.run_id)?;
    let result = services
        .hand_over(encoder, assigned, Instant::now() + STREAM_ANSWER_TIMEOUT)
        .await;
    assert!(result.is_err_and(|error| error.code()
        == af_core::error_code::INTERNAL_OPERATION_FAILED
        && matches!(error.kind(), crate::error::ErrorKind::Closed)));
    assert_eq!(services.handle.snapshot.lock().credits, 1);
    assert_eq!(services.handle.snapshot.lock().assignments_sent, 0);
    connection.close().await;
    sqlx::query("DELETE FROM runner.runners WHERE id = $1")
        .bind(runner)
        .execute(&mut *owner.acquire().await?)
        .await?;
    db.close().await;
    owner.close().await;
    lane.cleanup().await;
    Ok(())
}
