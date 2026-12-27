//! Single-statement renewal counter proofs, selftest/parks/closing, and fallback coverage.

use std::borrow::Cow;

use af_core::{clock, id::Uuid7};
use af_wire::runner::{
    CapabilityReport, HeartbeatRequest, HostFacts, Isolation, Kvm, ParkedFleets, SandboxEngine,
    SelftestCheck, SelftestReport,
};
use afd_db::test_util::{
    mint_id,
    statements::{Window, counted_database},
};
use afd_runner::{
    NO_REPORT,
    capacity::authority::{Authority, Decision, Refusal},
    heartbeat::parked,
};
use jiff::Timestamp;

use super::{fixture::HeartbeatFixture, open_connection};

pub(super) const fn steady_report() -> CapabilityReport<'static> {
    CapabilityReport {
        durable_tasks_v1: true,
        build_id: None,
        engine: SandboxEngine::Firecracker,
        isolation: Isolation::HardwareVm,
        kvm: Kvm::Usable,
        sandboxes_max: Some(4),
    }
}

pub(super) fn steady_beat() -> HeartbeatRequest<'static> {
    HeartbeatRequest {
        capability_report: Some(steady_report()),
        selftest: None,
        parked: ParkedFleets(Vec::new()),
        closing: false,
        host: HostFacts {
            cpu_count: Some(4),
            memory_bytes: Some(8_589_934_592),
            free_disk_bytes: Some(42_949_672_960),
        },
    }
}

async fn assert_counted_beat(
    fixture: &HeartbeatFixture,
    counter: &afd_db::Db,
    authority: &Authority,
    active_attempts: &[Uuid7],
    expected_cancelled: &[Uuid7],
) {
    let window = Window::open(counter).await;
    let Decision::Allowed(reply) = fixture
        .runners
        .renew_connection(
            authority,
            &steady_beat(),
            None,
            active_attempts,
            clock::now(),
        )
        .await
        .expect("steady beat")
    else {
        panic!("steady beat must succeed");
    };
    let ran = window.close().await;
    assert_eq!(
        ran.total(),
        1,
        "steady renew_connection must execute 1 SQL statement: {:?}",
        ran.statements()
    );
    assert!(reply.heartbeat_expires_at.is_some());
    assert_eq!(reply.cancel_attempts, expected_cancelled);
}

#[tokio::test]
async fn steady_state_renew_connection_runs_in_one_statement_idle_and_active() {
    let (lane, counter) = counted_database().await;
    let fixture = HeartbeatFixture::create_in_lane(lane, 4).await;
    let confirmed = open_connection(&fixture, None).await;
    let Decision::Allowed(first) = fixture
        .runners
        .renew_connection(
            &confirmed.authority,
            &steady_beat(),
            None,
            &[],
            clock::now(),
        )
        .await
        .expect("initial beat")
    else {
        panic!("initial beat must succeed");
    };
    assert!(first.recovered);

    assert_counted_beat(&fixture, &counter, &confirmed.authority, &[], &[]).await;

    let attempts = fixture
        .seed_attempts(confirmed.authority.connection(), 2, 1)
        .await;
    let [(_, live_run), (_, cancelled_run)] = attempts.as_slice() else {
        panic!("expected 2 seeded attempts");
    };
    let live_run = live_run.clone();
    let cancelled_run = cancelled_run.clone();
    let missing_run = mint_id();
    sqlx::query("UPDATE loops.runs SET cancel_requested_at = now() WHERE id = $1")
        .bind(&cancelled_run)
        .execute(&mut *fixture.db.acquire().await.expect("pooled conn"))
        .await
        .expect("mark run cancelled");
    let mut expected = vec![cancelled_run.clone(), missing_run.clone()];
    expected.sort();
    assert_counted_beat(
        &fixture,
        &counter,
        &confirmed.authority,
        &[live_run, cancelled_run, missing_run],
        &expected,
    )
    .await;

    counter.close().await;
    fixture.cleanup().await;
}

fn passing_selftest_beat() -> HeartbeatRequest<'static> {
    HeartbeatRequest {
        selftest: Some(SelftestReport {
            checks: vec![SelftestCheck {
                name: Cow::Borrowed("probe"),
                ok: true,
                detail: Cow::Borrowed("ok"),
            }],
            all_ok: true,
            sandbox_tier: Cow::Borrowed("firecracker"),
            network_policy: Cow::Borrowed("allow_all"),
        }),
        closing: true,
        ..steady_beat()
    }
}

#[tokio::test]
async fn renew_connection_handles_selftest_parks_and_closing() {
    let fixture = HeartbeatFixture::create(2).await;
    let confirmed = open_connection(&fixture, None).await;
    fixture
        .runners
        .platform()
        .request_selftest(&fixture.runner_id)
        .await
        .expect("request selftest");
    let Decision::Allowed(asked) = fixture
        .runners
        .renew_connection(
            &confirmed.authority,
            &steady_beat(),
            None,
            &[],
            clock::now(),
        )
        .await
        .expect("beat seeing selftest request")
    else {
        panic!("expected allowed beat");
    };
    assert!(asked.selftest_requested);

    let unknown_parked = mint_id();
    let proved = parked::prove(ParkedFleets(vec![Cow::Borrowed(unknown_parked.as_str())]))
        .expect("proved parked list");
    let Decision::Allowed(reported) = fixture
        .runners
        .renew_connection(
            &confirmed.authority,
            &passing_selftest_beat(),
            Some(&proved),
            &[],
            clock::now(),
        )
        .await
        .expect("beat reporting selftest and closing")
    else {
        panic!("expected allowed selftest beat");
    };
    assert!(!reported.selftest_requested);
    assert_eq!(reported.release_parked, vec![unknown_parked.to_string()]);
    fixture.cleanup().await;
}

async fn assert_fallback_refusal(
    fixture: &HeartbeatFixture,
    authority: &Authority,
    pre_epoch: Timestamp,
    expected: Refusal,
) {
    let Decision::Refused(actual) = fixture
        .runners
        .renew_connection(authority, &NO_REPORT, None, &[], pre_epoch)
        .await
        .expect("fallback refusal")
    else {
        panic!("expected Refused({expected:?}) on fallback");
    };
    assert_eq!(actual, expected);
}

async fn expire_connection(fixture: &HeartbeatFixture, conn_id: &Uuid7) {
    sqlx::query(
        "UPDATE runner.connections SET heartbeat_expires_at = clock_timestamp() - interval '1 second' WHERE id = $1",
    )
    .bind(conn_id)
    .execute(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("expire connection for fallback");
}

#[tokio::test]
async fn renew_connection_entropy_fallback_preserves_allow_and_refusals() {
    let fixture = HeartbeatFixture::create(2).await;
    let confirmed = open_connection(&fixture, None).await;
    let pre_epoch = Timestamp::from_second(-1).expect("valid negative timestamp");
    let missing = mint_id();
    let Decision::Allowed(ok) = fixture
        .runners
        .renew_connection(
            &confirmed.authority,
            &NO_REPORT,
            None,
            std::slice::from_ref(&missing),
            pre_epoch,
        )
        .await
        .expect("entropy fallback succeeds")
    else {
        panic!("fallback on live owner must succeed");
    };
    assert!(ok.heartbeat_expires_at.is_some());
    assert_eq!(ok.cancel_attempts, vec![missing]);

    expire_connection(&fixture, confirmed.authority.connection()).await;
    assert_fallback_refusal(
        &fixture,
        &confirmed.authority,
        pre_epoch,
        Refusal::Superseded,
    )
    .await;

    fixture
        .runners
        .platform()
        .rotate_token(&fixture.runner_id, "fallback-test", clock::now())
        .await
        .expect("rotate token");
    assert_fallback_refusal(
        &fixture,
        &confirmed.authority,
        pre_epoch,
        Refusal::Credential,
    )
    .await;
    fixture.cleanup().await;
}
