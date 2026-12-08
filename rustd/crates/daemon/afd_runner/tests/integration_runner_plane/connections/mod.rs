//! Real ownership changes fence both optimistic acquisition and locked grants.

mod races;

use af_core::{clock, error_code, id::Uuid7};
use afd_auth::directory::Digest;
use afd_runner::capacity::{
    self,
    authority::{Authority, Decision, Refusal},
};
use sqlx::Connection as _;

use super::{Fixture, enrolment};

type TestResult<T = ()> = afd_runner::Result<T, Box<dyn std::error::Error + Send + Sync>>;

async fn enrol(fixture: &mut Fixture) -> TestResult<(Uuid7, Digest)> {
    let enrolled = fixture
        .runners
        .register(&enrolment(), "user_operator", clock::now())
        .await?;
    fixture.enrolled.push(enrolled.runner_id.clone());
    fixture.host_reported(&enrolled.runner_id).await;
    Ok((enrolled.runner_id, enrolled.token.digest().clone()))
}

async fn acquire(
    fixture: &Fixture,
    runner: &Uuid7,
    digest: &Digest,
    previous: Option<&Uuid7>,
) -> TestResult<Authority> {
    match fixture
        .runners
        .acquire_connection(runner, digest.clone(), previous, clock::now())
        .await?
    {
        Decision::Allowed(authority) => Ok(authority),
        Decision::Refused(_) => Err("expected the live opening to acquire ownership".into()),
    }
}

async fn can_assign(fixture: &Fixture, authority: &Authority) -> TestResult<bool> {
    let mut connection = fixture.database.acquire().await?;
    let mut transaction = connection.begin().await?;
    let fleet = afd_db::test_util::mint_id();
    let available = capacity::lock(
        &mut transaction,
        authority,
        capacity::Work::Fleet(&fleet),
        None,
    )
    .await?
    .is_some_and(capacity::Capacity::can_assign);
    transaction.commit().await?;
    Ok(available)
}

#[tokio::test]
async fn a_replaced_connection_cannot_regain_ownership_through_automatic_resume() -> TestResult {
    let mut fixture = Fixture::create().await;
    let (runner, digest) = enrol(&mut fixture).await?;
    let first = acquire(&fixture, &runner, &digest, None).await?;
    assert!(can_assign(&fixture, &first).await?);
    let second = acquire(&fixture, &runner, &digest, None).await?;
    assert_ne!(first.connection(), second.connection());
    assert_eq!(
        fixture.runners.check_connection(&first).await?,
        Decision::Refused(Refusal::Superseded)
    );
    assert!(!can_assign(&fixture, &first).await?);
    assert!(can_assign(&fixture, &second).await?);
    let refused = fixture
        .runners
        .acquire_connection(
            &runner,
            digest.clone(),
            Some(first.connection()),
            clock::now(),
        )
        .await?;
    assert_eq!(refused, Decision::Refused(Refusal::Superseded));
    assert_eq!(
        fixture.runners.check_connection(&second).await?,
        Decision::Allowed(())
    );
    let resumed = acquire(&fixture, &runner, &digest, Some(second.connection())).await?;
    assert_eq!(
        resumed.connection(),
        second.connection(),
        "transient reconnect reuses the open host connection row in place"
    );
    assert!(can_assign(&fixture, &resumed).await?);
    let restarted = acquire(&fixture, &runner, &digest, None).await?;
    assert_ne!(restarted.connection(), resumed.connection());
    assert_eq!(
        fixture.runners.check_connection(&resumed).await?,
        Decision::Refused(Refusal::Superseded)
    );
    assert!(can_assign(&fixture, &restarted).await?);
    assert_eq!(
        Refusal::Superseded.code(),
        error_code::RUN_STREAM_SUPERSEDED
    );
    fixture.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn rotation_refuses_old_acquisition_and_old_locked_grants() -> TestResult {
    let mut fixture = Fixture::create().await;
    let (runner, digest) = enrol(&mut fixture).await?;
    let old = acquire(&fixture, &runner, &digest, None).await?;
    let rotated = fixture
        .runners
        .platform()
        .rotate_token(&runner, "connection-test", clock::now())
        .await?;
    assert_eq!(
        fixture.runners.check_connection(&old).await?,
        Decision::Refused(Refusal::Credential)
    );
    assert!(!can_assign(&fixture, &old).await?);
    assert_eq!(
        fixture
            .runners
            .acquire_connection(&runner, digest, None, clock::now())
            .await?,
        Decision::Refused(Refusal::Credential)
    );
    let current = acquire(&fixture, &runner, rotated.digest(), None).await?;
    assert!(can_assign(&fixture, &current).await?);
    assert_eq!(
        Refusal::Credential.code(),
        error_code::RUN_INVALID_RUNNER_TOKEN
    );
    fixture.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn a_connection_proof_never_authorizes_another_host_and_debug_omits_its_digest() -> TestResult
{
    let mut fixture = Fixture::create().await;
    let (runner, digest) = enrol(&mut fixture).await?;
    let (other, _) = enrol(&mut fixture).await?;
    let authority = acquire(&fixture, &runner, &digest, None).await?;
    let mut connection = fixture.database.acquire().await?;
    let mut transaction = connection.begin().await?;
    let guard = capacity::Guard::from((&other, &authority));
    assert!(!format!("{guard:?}").contains(digest.as_str()));
    assert!(!format!("{authority:?}").contains(digest.as_str()));
    assert!(
        capacity::lock(&mut transaction, guard, capacity::Work::Existing, None)
            .await?
            .is_none()
    );
    transaction.commit().await?;
    drop(connection);
    fixture.cleanup().await;
    Ok(())
}

// Value: protects=an operator's cordon or drain pauses a host instead of
// stopping it, and lifting it lets the same credential reconnect and take work;
// fails_when=cordon or drain is refused as revoked, or the lifted host stays
// refused; seam=the connection authority over live Postgres.
#[tokio::test]
async fn a_cordoned_runner_waits_and_resumes_on_uncordon() -> TestResult {
    use afd_api_wire::admin::RunnerAdminAction;
    let mut fixture = Fixture::create().await;
    for (pause, lift) in [
        (RunnerAdminAction::Cordon, RunnerAdminAction::Uncordon),
        (RunnerAdminAction::Drain, RunnerAdminAction::Undrain),
    ] {
        let (runner, digest) = enrol(&mut fixture).await?;
        let authority = acquire(&fixture, &runner, &digest, None).await?;
        let operator = fixture.runners.platform();
        operator
            .transition(&runner, pause, "connection-test", clock::now())
            .await?;
        assert_eq!(
            fixture.runners.check_connection(&authority).await?,
            Decision::Refused(Refusal::Paused)
        );
        assert_eq!(
            fixture
                .runners
                .acquire_connection(&runner, digest.clone(), None, clock::now())
                .await?,
            Decision::Refused(Refusal::Paused),
            "{pause:?}"
        );
        assert!(!can_assign(&fixture, &authority).await?);
        operator
            .transition(&runner, lift, "connection-test", clock::now())
            .await?;
        let resumed = acquire(&fixture, &runner, &digest, None).await?;
        assert!(can_assign(&fixture, &resumed).await?, "{lift:?}");
    }
    assert_eq!(Refusal::Paused.code(), error_code::RUN_ADMIN_PAUSED);
    fixture.cleanup().await;
    Ok(())
}

// Value: protects=a revoked or deleted host still stops: revocation is terminal
// and deletion leaves its credential unknown; fails_when=revoke is treated as a
// pause; seam=the connection authority over live Postgres.
#[tokio::test]
async fn a_revoked_runner_still_stops() -> TestResult {
    use afd_api_wire::admin::RunnerAdminAction;
    let mut fixture = Fixture::create().await;
    let (runner, digest) = enrol(&mut fixture).await?;
    let authority = acquire(&fixture, &runner, &digest, None).await?;
    fixture
        .runners
        .platform()
        .transition(
            &runner,
            RunnerAdminAction::Revoke,
            "connection-test",
            clock::now(),
        )
        .await?;
    assert_eq!(
        fixture.runners.check_connection(&authority).await?,
        Decision::Refused(Refusal::Revoked)
    );
    assert_eq!(
        fixture
            .runners
            .acquire_connection(&runner, digest, None, clock::now())
            .await?,
        Decision::Refused(Refusal::Revoked)
    );
    assert!(!can_assign(&fixture, &authority).await?);
    fixture.runners.platform().delete_revoked(&runner).await?;
    assert_eq!(
        fixture.runners.check_connection(&authority).await?,
        Decision::Refused(Refusal::Credential)
    );
    let absent = afd_db::test_util::mint_id();
    let digest = Digest::of_minted("absent-connection-fixture");
    assert_eq!(
        fixture
            .runners
            .acquire_connection(&absent, digest, None, clock::now())
            .await?,
        Decision::Refused(Refusal::Credential)
    );
    assert_eq!(Refusal::Revoked.code(), error_code::RUN_ADMIN_STATE_BLOCKED);
    fixture.cleanup().await;
    Ok(())
}
