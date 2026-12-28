//! Issue's refusals that are not about the assignment: a host that may not take
//! work, and an event the turn ledger never minted.
//!
//! `test_integration_run_issue.rs` proves the fenced insert. These prove the two
//! checks around it — the host row the insert locks, and the turn stamp
//! the narrative log owes — each answer a verdict rather than a fault.
//!
//! Named `test_integration_*`; `make test-integration` runs them.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::time::Duration;

use af_core::clock;
use af_crypto::entropy::Entropy;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window};
use afd_fleet::run::{Billed, Refused};
use afd_runner::{Runners, capacity::authority::Decision};
use sqlx::Connection as _;

use crate::seed;
use crate::support;

use self::seed::{MODEL, POSTURE, PROVIDER, Seeded, seeded};
use self::support::Fixtures;

/// A host the daemon does not know, and a host whose verdict went degraded,
/// are issued no run; the assignment stays good, so the same host takes it once
/// its verdict clears.
#[tokio::test]
async fn test_a_host_that_may_not_take_work_is_issued_no_run() {
    let fixtures = Fixtures::create().await;
    let Seeded {
        runners: [runner],
        fleet,
        tenant,
        ..
    } = seeded::<1>(&fixtures).await;
    let runs = fixtures.runs();
    let now = fixtures.enrolled_at();
    let tenant_id = tenant.clone();
    let billed = Billed {
        tenant_id: &tenant_id,
        posture: POSTURE,
        provider: PROVIDER,
        model: MODEL,
    };
    let held = seed::select_fleet(&runs, &runner, &fleet)
        .await
        .expect("the fleet is leasable");
    let degrade = |reason: Option<&'static str>| {
        let fixtures = &fixtures;
        let runner = runner.clone();
        async move {
            sqlx::query("UPDATE runner.runners SET degraded_reason = $2 WHERE id = $1")
                .bind(runner)
                .bind(reason)
                .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
                .await
                .expect("the host's verdict is written");
        }
    };

    let unknown = runs
        .issue(&afd_db::test_util::mint_id(), &held, billed, now)
        .await
        .expect("an unknown host is a verdict");
    degrade(Some("cgroup controller missing")).await;
    let degraded = runs
        .issue(&runner, &held, billed, now)
        .await
        .expect("a degraded host is a verdict");
    degrade(None).await;
    let cleared = runs
        .issue(&runner, &held, billed, now)
        .await
        .expect("the healthy host's insert answers");

    assert_eq!(
        (unknown.err(), degraded.err()),
        (Some(Refused::HostUnproven), Some(Refused::HostClosed)),
        "a host with no row, and a degraded host, take no work"
    );
    assert!(cleared.is_ok(), "the assignment survived both refusals");
    fixtures.cleanup().await;
}

// Value: protects=folded Statement 1 issues 1 lock query (0 solo scope/host
// locks), keeps Refused::Scope ahead of Refused::HostUnproven, and never locks
// runner.runners when the fleet is archived; fails_when=statement splits back
// into 2 round-trips or locks runner before checking fleet; seam=pg_stat_statements
// Window + live FOR UPDATE lock on runner.runners.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_folded_issue_scope_and_host_lock_cost_and_precedence() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let Seeded {
        runners: [runner],
        fleet,
        tenant,
        ..
    } = seeded::<1>(&fixtures).await;
    let runs = fixtures.runs();
    let now = fixtures.enrolled_at();
    let billed = Billed {
        tenant_id: &tenant,
        posture: POSTURE,
        provider: PROVIDER,
        model: MODEL,
    };
    let held = seed::select_fleet(&runs, &runner, &fleet)
        .await
        .expect("the fleet is leasable");

    // 1. Active fleet + unknown runner -> Refused::HostUnproven in 1 folded lock query.
    let window = Window::open(&owner).await;
    let missing_host = runs
        .issue(&afd_db::test_util::mint_id(), &held, billed, now)
        .await
        .expect("unknown host answers cleanly");
    let ran = window.close().await;
    assert_eq!(missing_host.err(), Some(Refused::HostUnproven));
    let folded_calls: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("identity.lock_workspace")
                && sql.contains("fleet.fleets")
                && sql.contains("runner.runners")
                && sql.contains("FOR UPDATE")
        })
        .map(|(_, calls)| *calls)
        .sum();
    assert_eq!(
        folded_calls,
        1,
        "issue Statement 1 must execute 1 folded lock query: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.total(),
        1,
        "Refused::HostUnproven must stop after Statement 1: {:?}",
        ran.statements()
    );
    for forbidden in [
        "SELECT worker_count, status,",
        "SELECT f.id FROM fleet.fleets f\nJOIN workspace w",
    ] {
        assert!(
            !ran.statements()
                .iter()
                .any(|(sql, _)| sql.contains(forbidden)),
            "solo lock `{forbidden}` must not run: {:?}",
            ran.statements()
        );
    }

    // 2. Archive the fleet: Refused::Scope wins over Refused::HostUnproven, and
    //    Statement 1 never touches/blocks on `runner.runners FOR UPDATE`.
    sqlx::query("UPDATE fleet.fleets SET status = $2 WHERE id = $1")
        .bind(&fleet)
        .bind(afd_api_wire::fleet::PatchStatus::Archived.as_str())
        .execute(&mut *fixtures.database.acquire().await.expect("archive conn"))
        .await
        .expect("archive fleet");

    let archived_missing_host = runs
        .issue(&afd_db::test_util::mint_id(), &held, billed, now)
        .await
        .expect("archived fleet + unknown host answers cleanly");
    assert_eq!(
        archived_missing_host.err(),
        Some(Refused::Scope),
        "Scope refusal must take precedence over HostUnproven"
    );

    let mut runner_holder = fixtures.database.acquire().await.expect("holder conn");
    let mut held_tx = runner_holder.begin().await.expect("holder tx");
    let locked_runner: af_core::id::Uuid7 =
        sqlx::query_scalar("SELECT id FROM runner.runners WHERE id = $1 FOR UPDATE")
            .bind(&runner)
            .fetch_one(&mut *held_tx)
            .await
            .expect("lock runner row exclusively");
    assert_eq!(locked_runner, runner);

    let archived_while_runner_locked = tokio::time::timeout(
        Duration::from_secs(2),
        runs.issue(&runner, &held, billed, now),
    )
    .await
    .expect("archived fleet must prune host CTE without blocking on runner.runners FOR UPDATE")
    .expect("archived fleet answers cleanly");
    assert_eq!(archived_while_runner_locked.err(), Some(Refused::Scope));

    held_tx.rollback().await.expect("release runner lock");
    drop(runner_holder);
    owner.close().await;
    fixtures.cleanup().await;
}

// Value: protects=folded Statement 1 enforces Guard::Connected (token_hash +
// connection_id) under FOR UPDATE; fails_when=connected authority check is
// dropped or bypassed; seam=Runs::for_connection over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_folded_issue_lock_enforces_connected_stream_authority() {
    let fixtures = Fixtures::create_isolated().await;
    let Seeded {
        runners: [runner],
        fleet,
        tenant,
        ..
    } = seeded::<1>(&fixtures).await;
    let runners = Runners::new(fixtures.database.clone(), Entropy::new());
    let first_token = runners
        .platform()
        .rotate_token(&runner, "issue-connected-1", clock::now())
        .await
        .expect("rotate first token");
    let Decision::Allowed(first_authority) = runners
        .acquire_connection(&runner, first_token.digest().clone(), None, clock::now())
        .await
        .expect("acquire first connection")
    else {
        unreachable!("fresh token acquires connection");
    };
    let runs_first = fixtures.runs().for_connection(first_authority);
    let now = fixtures.enrolled_at();
    let billed = Billed {
        tenant_id: &tenant,
        posture: POSTURE,
        provider: PROVIDER,
        model: MODEL,
    };

    // Supersede connection_id with the same token digest -> first_authority is HostUnproven.
    let Decision::Allowed(second_authority) = runners
        .acquire_connection(&runner, first_token.digest().clone(), None, clock::now())
        .await
        .expect("acquire second connection")
    else {
        unreachable!("same token supersedes connection");
    };
    let runs_second = fixtures.runs().for_connection(second_authority);
    let held = seed::select_fleet(&fixtures.runs(), &runner, &fleet)
        .await
        .expect("fleet is leasable");

    let superseded = runs_first
        .issue(&runner, &held, billed, now)
        .await
        .expect("superseded connection is a verdict");
    assert_eq!(superseded.err(), Some(Refused::HostUnproven));

    // Rotate token_hash while connection_id still matches second_authority -> HostUnproven.
    let third_token = runners
        .platform()
        .rotate_token(&runner, "issue-connected-2", clock::now())
        .await
        .expect("rotate second token");
    let wrong_token = runs_second
        .issue(&runner, &held, billed, now)
        .await
        .expect("stale token is a verdict");
    assert_eq!(wrong_token.err(), Some(Refused::HostUnproven));

    // Acquire matching connection for the rotated token -> succeeds.
    let Decision::Allowed(third_authority) = runners
        .acquire_connection(&runner, third_token.digest().clone(), None, clock::now())
        .await
        .expect("acquire third connection")
    else {
        unreachable!("rotated token acquires connection");
    };
    let runs_third = fixtures.runs().for_connection(third_authority);
    let issued = runs_third
        .issue(&runner, &held, billed, now)
        .await
        .expect("valid connected authority answers");
    assert!(
        issued.is_ok(),
        "valid connected authority should issue run: {issued:?}"
    );
    fixtures.cleanup().await;
}
