//! Refusal precedence and malformed stored assignment proofs for `Runners::renew_connection`.

use af_core::{clock, error_code, id::Uuid7};
use afd_api_wire::admin::RunnerAdminAction;
use afd_runner::capacity::authority::{Authority, Decision, Refusal};

use super::{fixture::HeartbeatFixture, open_connection, renew::steady_beat};

async fn timestamps(
    fixture: &HeartbeatFixture,
    conn_id: &Uuid7,
) -> (jiff_sqlx::Timestamp, jiff_sqlx::Timestamp) {
    sqlx::query_as(
        "SELECT r.last_seen_at, c.heartbeat_expires_at \
         FROM runner.runners r \
         JOIN runner.connections c ON c.id = $2 \
         WHERE r.id = $1",
    )
    .bind(&fixture.runner_id)
    .bind(conn_id)
    .fetch_one(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("read runner and connection timestamps")
}

async fn assert_refused_without_mutation(
    fixture: &HeartbeatFixture,
    authority: &Authority,
    expected: Refusal,
) {
    let before = timestamps(fixture, authority.connection()).await;
    let Decision::Refused(actual) = fixture
        .runners
        .renew_connection(authority, &steady_beat(), None, &[], clock::now())
        .await
        .expect("refusal is a Decision, not an Err")
    else {
        panic!("expected Refused({expected:?})");
    };
    assert_eq!(actual, expected);
    let after = timestamps(fixture, authority.connection()).await;
    assert_eq!(before, after, "refused {expected:?} must mutate nothing");
}

#[tokio::test]
async fn renew_connection_connection_refusals_mutate_nothing() {
    let fixture = HeartbeatFixture::create(2).await;
    let first = open_connection(&fixture, None).await;
    let second = open_connection(&fixture, None).await;
    assert_refused_without_mutation(&fixture, &first.authority, Refusal::Superseded).await;

    sqlx::query("UPDATE runner.connections SET closed_at = clock_timestamp() WHERE id = $1")
        .bind(second.authority.connection())
        .execute(&mut *fixture.db.acquire().await.expect("pooled conn"))
        .await
        .expect("close connection");
    assert_refused_without_mutation(&fixture, &second.authority, Refusal::Superseded).await;

    let third = open_connection(&fixture, None).await;
    sqlx::query(
        "UPDATE runner.connections SET heartbeat_expires_at = clock_timestamp() - interval '1 second' WHERE id = $1",
    )
    .bind(third.authority.connection())
    .execute(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("expire connection");
    assert_refused_without_mutation(&fixture, &third.authority, Refusal::Superseded).await;

    let fourth = open_connection(&fixture, None).await;
    sqlx::query("UPDATE runner.runners SET connection_id = NULL WHERE id = $1")
        .bind(&fixture.runner_id)
        .execute(&mut *fixture.db.acquire().await.expect("pooled conn"))
        .await
        .expect("clear runner connection_id");
    assert_refused_without_mutation(&fixture, &fourth.authority, Refusal::Superseded).await;
    fixture.cleanup().await;
}

async fn transition(fixture: &HeartbeatFixture, action: RunnerAdminAction) {
    fixture
        .runners
        .platform()
        .transition(
            &fixture.runner_id,
            action,
            "renew-refusal-test",
            clock::now(),
        )
        .await
        .expect("runner admin transition");
}

#[tokio::test]
async fn renew_connection_admin_and_credential_refusals_mutate_nothing() {
    let fixture = HeartbeatFixture::create(2).await;
    let initial = open_connection(&fixture, None).await;
    transition(&fixture, RunnerAdminAction::Cordon).await;
    assert_refused_without_mutation(&fixture, &initial.authority, Refusal::Paused).await;
    transition(&fixture, RunnerAdminAction::Uncordon).await;

    let platform = fixture.runners.platform();
    let rotated = platform
        .rotate_token(&fixture.runner_id, "renew-refusal-test", clock::now())
        .await
        .expect("rotate token");
    assert_refused_without_mutation(&fixture, &initial.authority, Refusal::Credential).await;

    let Decision::Allowed(replacement) = fixture
        .runners
        .acquire_connection(
            &fixture.runner_id,
            rotated.digest().clone(),
            None,
            clock::now(),
        )
        .await
        .expect("acquire with rotated token")
    else {
        panic!("expected rotated acquisition");
    };
    transition(&fixture, RunnerAdminAction::Revoke).await;
    assert_refused_without_mutation(&fixture, &replacement, Refusal::Revoked).await;
    platform
        .delete_revoked(&fixture.runner_id)
        .await
        .expect("delete revoked runner");
    let Decision::Refused(deleted_refusal) = fixture
        .runners
        .renew_connection(&replacement, &steady_beat(), None, &[], clock::now())
        .await
        .expect("deleted runner is Credential refusal")
    else {
        panic!("expected Credential refusal on deleted runner");
    };
    assert_eq!(deleted_refusal, Refusal::Credential);
    fixture.cleanup().await;
}

async fn set_runner_column(owner: &afd_db::Db, runner_id: &Uuid7, assignment: &str) {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE runner.runners SET {assignment} WHERE id = $1"
    )))
    .bind(runner_id)
    .execute(&mut *owner.acquire().await.expect("owner conn"))
    .await
    .expect("update runner column");
}

#[tokio::test]
async fn renew_connection_rejects_malformed_assignment_without_writing() {
    let fixture = HeartbeatFixture::create(2).await;
    let confirmed = open_connection(&fixture, None).await;
    let owner = fixture
        .lane
        .open(afd_db::config::DbRole::Migrator, &[])
        .await;
    let cases = [
        (
            "sandbox_tier = 'invalid_tier'",
            "sandbox_tier = 'firecracker'",
        ),
        (
            "network_policy = 'invalid_policy'",
            "network_policy = 'allow_all'",
        ),
        (
            "registry_allowlist = '{}'::jsonb",
            "registry_allowlist = '[]'::jsonb",
        ),
        (
            "registry_allowlist = '[123]'::jsonb",
            "registry_allowlist = '[]'::jsonb",
        ),
    ];
    for (corrupt, restore) in cases {
        set_runner_column(&owner, &fixture.runner_id, corrupt).await;
        let before = timestamps(&fixture, confirmed.authority.connection()).await;
        let err = fixture
            .runners
            .renew_connection(
                &confirmed.authority,
                &steady_beat(),
                None,
                &[],
                clock::now(),
            )
            .await
            .expect_err("malformed stored assignment must fail");
        assert_eq!(err.code(), error_code::INTERNAL_DB_QUERY);
        let after = timestamps(&fixture, confirmed.authority.connection()).await;
        assert_eq!(before, after, "corrupt `{corrupt}` must not write liveness");
        set_runner_column(&owner, &fixture.runner_id, restore).await;
    }
    owner.close().await;
    fixture.cleanup().await;
}
