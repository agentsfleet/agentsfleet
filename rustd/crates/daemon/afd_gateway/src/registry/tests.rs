//! Registry lifetime and delayed registration follow the durable host owner.

use super::Registry;
use crate::connection::ConnectionHandle;
use crate::fixture::registration;
use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use afd_db::{config::DbRole, test_util::TestDatabase};
use afd_runner::{
    Runners,
    capacity::authority::{Authority, Decision},
};
use std::sync::Arc;

type TestResult = crate::Result<(), Box<dyn std::error::Error + Send + Sync>>;

#[test]
fn dropping_an_old_registration_cannot_remove_its_replacement() -> TestResult {
    let registry = Arc::new(Registry::default());
    let runner = Uuid7::parse("019f0000-0000-7000-8000-000000000001")?;
    let a = ConnectionHandle::fixture(
        runner.clone(),
        Uuid7::parse("019f0000-0000-7000-8000-000000000002")?,
    );
    let b = ConnectionHandle::fixture(
        runner,
        Uuid7::parse("019f0000-0000-7000-8000-000000000003")?,
    );
    let first = registry.register(&a)?;
    let second = registry.register(&b)?;
    drop(first);
    assert!(a.is_superseded());
    assert!(!b.is_superseded());
    assert_eq!(
        registry
            .candidates(
                &std::collections::HashSet::new(),
                &std::collections::HashSet::new()
            )
            .len(),
        1
    );
    drop(second);
    assert_eq!(
        registry
            .candidates(
                &std::collections::HashSet::new(),
                &std::collections::HashSet::new()
            )
            .len(),
        0
    );
    Ok(())
}

mod test_integration_registry {
    use super::*;

    #[tokio::test]
    async fn a_delayed_old_owner_cannot_register_over_the_new_owner() -> TestResult {
        let lane = TestDatabase::shared();
        let database = lane.open(DbRole::Api, &[]).await;
        let owner = lane.open(DbRole::Migrator, &[]).await;
        let runners = Runners::new(database.clone(), Entropy::new());
        let request = registration();
        let enrolled = runners
            .register(&request, "fixture:platform-operator", clock::now())
            .await?;
        let runner = &enrolled.runner_id;
        let a = allowed(
            runners
                .acquire_connection(runner, enrolled.token.digest().clone(), None, clock::now())
                .await?,
        )?;
        // B commits and registers while A is delayed rebuilding its run cache.
        let b = allowed(
            runners
                .acquire_connection(runner, enrolled.token.digest().clone(), None, clock::now())
                .await?,
        )?;
        let registry = Arc::new(Registry::default());
        let current = ConnectionHandle::fixture(runner.clone(), b.connection().clone());
        let registration = registry.register_current(&current, &b, &database).await?;
        let delayed = ConnectionHandle::fixture(runner.clone(), a.connection().clone());
        let refused = registry.register_current(&delayed, &a, &database).await;
        assert!(
            refused.is_err_and(|error| error.code() == af_core::error_code::RUN_STREAM_SUPERSEDED)
        );
        assert!(!current.is_superseded());
        assert_only_candidate(&registry, &b)?;
        check_reused_revision(&runners, &database, &registry, &enrolled, &b).await?;
        assert!(current.is_superseded());
        drop(registration);
        sqlx::query("DELETE FROM runner.runners WHERE id = $1")
            .bind(runner)
            .execute(&mut *owner.acquire().await?)
            .await?;
        database.close().await;
        owner.close().await;
        lane.cleanup().await;
        Ok(())
    }

    fn assert_only_candidate(registry: &Registry, expected: &Authority) -> TestResult {
        let candidates = registry.candidates(
            &std::collections::HashSet::new(),
            &std::collections::HashSet::new(),
        );
        assert_eq!(candidates.len(), 1);
        assert_eq!(
            candidates
                .first()
                .ok_or("the current owner is a candidate")?
                .connection_id,
            *expected.connection()
        );
        Ok(())
    }

    // Value: protects=a reconnect that resumes the same connection ID;
    // fails_when=a delayed registration can displace its newer revision;
    // seam=the durable host lock and the replica registry.
    async fn check_reused_revision(
        runners: &Runners,
        database: &afd_db::Db,
        registry: &Arc<Registry>,
        enrolled: &afd_runner::Enrolled,
        previous: &Authority,
    ) -> TestResult {
        let runner = &enrolled.runner_id;
        let resumed = allowed(
            runners
                .acquire_connection(
                    runner,
                    enrolled.token.digest().clone(),
                    Some(previous.connection()),
                    clock::now(),
                )
                .await?,
        )?;
        assert_eq!(resumed.connection(), previous.connection());
        assert_ne!(resumed.initial_revision(), previous.initial_revision());
        let next = ConnectionHandle::fixture(runner.clone(), resumed.connection().clone());
        let _registration = registry.register_current(&next, &resumed, database).await?;
        let late = ConnectionHandle::fixture(runner.clone(), previous.connection().clone());
        let refused = registry.register_current(&late, previous, database).await;
        assert!(refused.is_err_and(|error| error.code()
            == af_core::error_code::INTERNAL_OPERATION_FAILED
            && matches!(error.kind(), crate::error::ErrorKind::Closed)));
        assert!(!next.is_superseded());
        Ok(())
    }
}

fn allowed(
    decision: Decision<Authority>,
) -> crate::Result<Authority, Box<dyn std::error::Error + Send + Sync>> {
    match decision {
        Decision::Allowed(authority) => Ok(authority),
        Decision::Refused(_) => Err("expected a current owner".into()),
    }
}

#[test]
fn a_recovery_request_remains_with_a_host_that_has_no_free_worker() -> TestResult {
    let registry = Arc::new(Registry::default());
    let runner = Uuid7::parse("019f0000-0000-7000-8000-000000000001")?;
    let connection = ConnectionHandle::fixture(runner.clone(), runner);
    let _registration = registry.register(&connection)?;
    connection.snapshot.lock().credits = 0;
    let wake = afd_bus::wake::Wake::default();
    wake.recheck();
    let recovery = wake
        .recovery()
        .ok_or("a requested recovery has an identity")?;
    registry.request_recovery(recovery);
    assert!(
        registry
            .candidates(
                &std::collections::HashSet::default(),
                &std::collections::HashSet::default()
            )
            .is_empty()
    );
    assert_eq!(connection.snapshot.lock().recovery_pending, Some(recovery));
    connection.snapshot.lock().credits = 1;
    assert_eq!(
        registry
            .candidates(
                &std::collections::HashSet::default(),
                &std::collections::HashSet::default()
            )
            .len(),
        1
    );
    assert_eq!(connection.snapshot.lock().recovery_pending, Some(recovery));
    Ok(())
}

#[test]
fn a_draining_replica_refuses_a_new_connection_and_drains_the_registered_one() -> TestResult {
    let registry = Arc::new(Registry::default());
    let runner = Uuid7::parse("019f0000-0000-7000-8000-000000000001")?;
    let registered = ConnectionHandle::fixture(runner.clone(), runner);
    let _registration = registry.register(&registered)?;
    registry.begin_drain();
    assert!(registry.is_draining());
    assert!(registered.drain.is_cancelled());
    assert!(!registered.stop.is_cancelled(), "drain lets it finish");
    let late = Uuid7::parse("019f0000-0000-7000-8000-000000000004")?;
    let refused = registry
        .register(&ConnectionHandle::fixture(late.clone(), late))
        .err();
    assert!(
        refused
            .as_ref()
            .is_some_and(|error| matches!(error.kind(), crate::error::ErrorKind::Closed)),
        "{refused:?}"
    );
    assert_eq!(registry.runners(), std::slice::from_ref(&registered.runner));
    Ok(())
}

#[test]
fn cancelling_every_connection_stops_each_registered_one() -> TestResult {
    let registry = Arc::new(Registry::default());
    let first = Uuid7::parse("019f0000-0000-7000-8000-000000000001")?;
    let second = Uuid7::parse("019f0000-0000-7000-8000-000000000002")?;
    let a = ConnectionHandle::fixture(first.clone(), first);
    let b = ConnectionHandle::fixture(second.clone(), second);
    let _registrations = (registry.register(&a)?, registry.register(&b)?);
    registry.cancel_all();
    assert!(a.stop.is_cancelled());
    assert!(b.stop.is_cancelled());
    Ok(())
}
