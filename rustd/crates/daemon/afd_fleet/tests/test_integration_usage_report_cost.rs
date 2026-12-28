//! Statement, round-trip, pool-checkout, and invariant proofs for mid-run usage
//! reporting (`RunService::record_usage_report`).
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use af_core::{clock, error_code, etag::sha256_hex, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::decision::{DecisionQuestion, NamedQuestion, NoulCriteria};
use af_wire::runner::{HeartbeatRequest, HostFacts, ParkedFleets};
use af_wire::usage::RequestUsage;
use afd_billing::Nanos;
use afd_billing::biller::RecordingBiller;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::{self, Ran, Window, transactions_begun};
use afd_fleet::durable_task::{
    DurableTaskDependencies, DurableTaskLifecycle as _, DurableTaskRun, DurableTasks,
    PreparedDurableTask, PreparedPlan,
};
use afd_fleet::run::{Committed, RunService};
use afd_turns::Turns;
use serde_json::json;

use crate::report_seed::{DEEP_POOL, Held, held as seed_held, held_in, held_turn};
use crate::support::Fixtures;

const READ_TX_CONTROL: &str = "SELECT COALESCE(sum(calls), 0)::bigint FROM pg_stat_statements \
       WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND toplevel \
         AND query ~* '^\\s*(BEGIN|START TRANSACTION|COMMIT|END|ROLLBACK|SAVEPOINT|RELEASE|ABORT)\\y' \
         AND userid <> (SELECT oid FROM pg_roles WHERE rolname = current_user)";

struct MeasuredReport {
    recorded_through: Option<u32>,
    acquires: u64,
    tx_begun: u64,
    tx_ctl: u64,
    ran: Ran,
}

async fn tx_control_calls(owner: &Db) -> u64 {
    let mut connection = owner
        .acquire()
        .await
        .expect("the counter must reach its database");
    let calls: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(READ_TX_CONTROL))
        .persistent(false)
        .fetch_one(&mut *connection)
        .await
        .expect("pg_stat_statements must answer");
    u64::try_from(calls).unwrap_or(0)
}

const fn line(seq: u32, at: jiff::Timestamp) -> RequestUsage {
    RequestUsage {
        seq,
        at,
        input_tokens: 400,
        cached_input_tokens: 50,
        cache_write_tokens: 0,
        cache_write_5m_tokens: 0,
        cache_write_1h_tokens: 0,
        output_tokens: 100,
    }
}

async fn count_model_lines(db: &Db, run_id: &Uuid7) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM billing.usage_events WHERE run_id = $1 AND kind = 'model'",
    )
    .bind(run_id)
    .fetch_one(&mut *db.acquire().await.expect("db"))
    .await
    .expect("count model lines")
}

async fn measure_usage_report(
    owner: &Db,
    db: &Db,
    plane: &RunService,
    (runner, run_id, fence): (&Uuid7, &Uuid7, u64),
    lines: &[RequestUsage],
    now: jiff::Timestamp,
) -> MeasuredReport {
    let acq_before = db.acquires();
    let tx_before = transactions_begun(owner).await;
    let tx_ctl_before = tx_control_calls(owner).await;
    let window = Window::open(owner).await;
    let recorded_through = plane
        .record_usage_report(runner, run_id, fence, lines, now)
        .await
        .expect("measured usage report succeeds");
    let ran = window.close().await;
    MeasuredReport {
        recorded_through,
        acquires: db.acquires() - acq_before,
        tx_begun: transactions_begun(owner).await - tx_before,
        tx_ctl: tx_control_calls(owner).await - tx_ctl_before,
        ran,
    }
}

async fn assert_byok_usage_cost(owner: &Db, held: &Held, plane: &RunService) {
    let run_id = &held.issued.run_id;
    let fence = held.fence.as_u64();
    sqlx::query("UPDATE loops.runs SET posture = 'self_managed' WHERE id = $1")
        .bind(run_id)
        .execute(&mut *held.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("switch posture to self_managed");

    for seq in [2_u32, 3_u32] {
        let m = measure_usage_report(
            owner,
            &held.fixtures.database,
            plane,
            (&held.runner, run_id, fence),
            &[line(seq, held.now)],
            held.now,
        )
        .await;
        assert_eq!(m.recorded_through, Some(seq));
        assert_eq!(m.acquires, 1);
        assert_eq!(m.ran.total(), 2, "{:?}", m.ran.statements());
        assert_eq!((m.tx_begun, m.tx_ctl), (1, 2));
        assert_eq!(m.ran.calls_containing("billing.wallets"), 0);
        assert_eq!(m.ran.calls_containing("fleet.tasks"), 0);
    }

    let empty = measure_usage_report(
        owner,
        &held.fixtures.database,
        plane,
        (&held.runner, run_id, fence),
        &[],
        held.now,
    )
    .await;
    assert_eq!(empty.recorded_through, Some(3));
    assert_eq!(empty.acquires, 1);
    assert_eq!(empty.ran.total(), 1, "{:?}", empty.ran.statements());
    assert_eq!((empty.tx_begun, empty.tx_ctl), (0, 0));
}

// Value: protects=mid-run plain-chat usage reporting uses 1 pool checkout,
// 3 SQL statements (5 RTs) on warm Platform, 2 SQL (4 RTs) on BYOK, and 2 SQL
// (2 RTs, 0 tx) on empty Platform reports with 0 fleet.tasks lock/record calls;
// fails_when=select/original_request_owner re-split, fleet.tasks locks run on
// non-task runs, SELECT MAX(seq) splits out, or funds_cover_at checks out a
// second connection; why_new=guards single-connection mid-run usage accounting;
// seam=pg_stat_statements + per-pool Db::acquires().
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_usage_report_plain_chat_platform_and_byok_cost() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let held = held_in(fixtures).await;
    held.fixtures
        .seed_model_rate(crate::seed::PROVIDER, crate::seed::MODEL)
        .await;
    let plane = held.fixtures.plane();
    let run_id = &held.issued.run_id;
    let fence = held.fence.as_u64();

    // 1. Cold Platform price-book miss rolls back, releases connection, loads pricing, and records seq 0.
    let first = plane
        .record_usage_report(&held.runner, run_id, fence, &[line(0, held.now)], held.now)
        .await
        .expect("cold warmup seq 0");
    assert_eq!(first, Some(0));

    // 2. Warm Platform mid-run report with seq 1: 1 acquire, 3 SQL, 5 RTs (down from 3 / 7 / 9).
    let warm = measure_usage_report(
        &owner,
        &held.fixtures.database,
        &plane,
        (&held.runner, run_id, fence),
        &[line(1, held.now)],
        clock::after(held.now, Duration::from_secs(1)),
    )
    .await;
    assert_eq!(warm.recorded_through, Some(1));
    assert_eq!(warm.acquires, 1, "{:?}", warm.ran.statements());
    assert_eq!(warm.ran.total(), 3, "{:?}", warm.ran.statements());
    assert_eq!((warm.tx_begun, warm.tx_ctl), (1, 2));
    assert_eq!(warm.ran.calls_containing("fleet.tasks"), 0);
    assert_eq!(warm.ran.calls_containing("SELECT MAX(seq)"), 0);
    assert_eq!(warm.ran.calls_containing("billing.wallets"), 1);

    // 3. Idempotent replay of seq 1 keeps 1 acquire / 3 SQL and writes no duplicate row.
    let replay = measure_usage_report(
        &owner,
        &held.fixtures.database,
        &plane,
        (&held.runner, run_id, fence),
        &[line(1, held.now)],
        held.now,
    )
    .await;
    assert_eq!(replay.recorded_through, Some(1));
    assert_eq!(replay.acquires, 1);
    assert_eq!(replay.ran.total(), 3, "{:?}", replay.ran.statements());
    assert_eq!(count_model_lines(&held.fixtures.database, run_id).await, 2);

    // 4. Empty Platform report on warm cache: 1 acquire, 2 SQL, 0 transactions (2 RTs, down from 5).
    let empty = measure_usage_report(
        &owner,
        &held.fixtures.database,
        &plane,
        (&held.runner, run_id, fence),
        &[],
        held.now,
    )
    .await;
    assert_eq!(empty.recorded_through, Some(1));
    assert_eq!(empty.acquires, 1);
    assert_eq!(empty.ran.total(), 2, "{:?}", empty.ran.statements());
    assert_eq!((empty.tx_begun, empty.tx_ctl), (0, 0));

    // 5. BYOK (`self_managed`) posture: cold + warm writes and empty probe.
    assert_byok_usage_cost(&owner, &held, &plane).await;

    owner.close().await;
    held.fixtures.cleanup().await;
}

// Value: protects=an unreadable price catalogue on cold miss fails open:
// usage lines are still recorded unpriced and funds_cover_at admits the run;
// fails_when=cold-miss price failure aborts usage recording or fails closed;
// seam=isolated DB with SELECT revoked on model.platform_model_prices.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_usage_report_cold_catalogue_outage_fails_open() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    let held = held_in(fixtures).await;
    sqlx::query("REVOKE SELECT ON model.platform_model_prices FROM api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("revoke price read");
    let plane = held.fixtures.plane();

    let recorded = plane
        .record_usage_report(
            &held.runner,
            &held.issued.run_id,
            held.fence.as_u64(),
            &[line(0, held.now)],
            held.now,
        )
        .await
        .expect("catalogue outage fails open and logs tokens unpriced");
    assert_eq!(recorded, Some(0));
    assert_eq!(
        count_model_lines(&held.fixtures.database, &held.issued.run_id).await,
        1
    );

    let empty = plane
        .record_usage_report(
            &held.runner,
            &held.issued.run_id,
            held.fence.as_u64(),
            &[],
            held.now,
        )
        .await
        .expect("empty report also fails open on catalogue outage");
    assert_eq!(empty, Some(0));

    owner.close().await;
    held.fixtures.cleanup().await;
}

async fn bind_and_attach_task(held: &Held, plane: &RunService) -> Uuid7 {
    let mut capability = crate::requests::capable();
    capability.durable_tasks_v1 = true;
    let parked = ParkedFleets(vec![Cow::Borrowed(held.fleet.as_str())]);
    let hb = HeartbeatRequest {
        capability_report: Some(capability),
        selftest: None,
        parked: parked.clone(),
        closing: false,
        host: HostFacts::default(),
    };
    let parked_fleets = afd_runner::heartbeat::parked::prove(parked);
    held.fixtures
        .runners()
        .heartbeat(
            &held.runner,
            &hb,
            parked_fleets.as_ref(),
            jiff::Timestamp::now(),
        )
        .await
        .expect("advertise durable_tasks_v1");
    sqlx::query("UPDATE runner.runners SET worker_count = 4 WHERE id = $1")
        .bind(&held.runner)
        .execute(&mut *held.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("raise worker capacity");

    let turns = Turns::new(
        held.fixtures.database.clone(),
        held.fixtures.bus().clone(),
        Entropy::new(),
    );
    let tasks = DurableTasks::new(
        held.runs.clone(),
        turns,
        DurableTaskDependencies::from(plane),
    );
    let plan = PreparedPlan::from_parts(
        held.turn_id.clone(),
        "usage-cost-task".to_owned(),
        vec![PreparedDurableTask::from_parts(
            "Track mid-run usage spend".to_owned(),
            "Track mid-run usage spend".to_owned(),
            vec![NamedQuestion {
                name: "complete".to_owned(),
                question: DecisionQuestion::Noul {
                    instructions: "Is work done?".to_owned(),
                    criteria: NoulCriteria {
                        yes: "Work is complete.".to_owned(),
                        no: "Work is incomplete.".to_owned(),
                    },
                },
            }],
            sha256_hex(b"usage-cost-task"),
            json!({"kind": "api_only"}).to_string(),
        )],
    );
    let bound = tasks
        .bind(
            DurableTaskRun {
                runner_id: &held.runner,
                run_id: &held.run_key,
                fencing_token: held.fence.as_u64(),
            },
            &plan,
        )
        .await
        .expect("bind task");
    let task_id = bound
        .items
        .first()
        .and_then(|item| item.durable_task_id.clone())
        .expect("task id");
    assert!(
        tasks
            .attach_run(&held.run_key, &task_id, 1)
            .await
            .expect("attach task run"),
        "task attaches to active run"
    );
    task_id
}

async fn read_task_model_spend(db: &Db, task_id: &Uuid7) -> i64 {
    sqlx::query_scalar("SELECT used_model_nanos FROM fleet.tasks WHERE id = $1")
        .bind(task_id)
        .fetch_one(&mut *db.acquire().await.expect("conn"))
        .await
        .expect("read task spend")
}

// Value: protects=durable-task runs still execute lock_for_run + usage_record
// in strict fleet.tasks -> billing.wallets lock order, accumulate task model
// spend, enforce task cancellation, and stay on 1 pool acquire / 5 SQL;
// fails_when=non-task skip accidentally suppresses task accounting or fenced
// task known-request recording; seam=pg_stat_statements + live fleet.tasks row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_usage_report_durable_task_keeps_locks_budget_and_cancellation() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let actor = afd_turns::view::steer_actor("native_durable_task_owner");
    let request = json!({"message": "Track mid-run usage spend"}).to_string();
    let held = held_turn(fixtures, &actor, &request).await;
    held.fixtures
        .seed_model_rate(crate::seed::PROVIDER, crate::seed::MODEL)
        .await;
    let plane = held.fixtures.plane();
    let task_id = bind_and_attach_task(&held, &plane).await;
    let task_run_id = &held.run_key;
    let task_fence = held.fence.as_u64();

    let warmup = plane
        .record_usage_report(
            &held.runner,
            task_run_id,
            task_fence,
            &[line(0, held.now)],
            held.now,
        )
        .await
        .expect("warmup task seq 0");
    assert_eq!(warmup, Some(0));

    let warm = measure_usage_report(
        &owner,
        &held.fixtures.database,
        &plane,
        (&held.runner, task_run_id, task_fence),
        &[line(1, held.now)],
        clock::after(held.now, Duration::from_secs(1)),
    )
    .await;
    assert_eq!(warm.recorded_through, Some(1));
    assert_eq!(warm.acquires, 1);
    assert_eq!(warm.ran.total(), 5, "{:?}", warm.ran.statements());
    assert_eq!((warm.tx_begun, warm.tx_ctl), (1, 2));
    assert_eq!(warm.ran.calls_containing("fleet.tasks"), 2);

    let spent_after_two = read_task_model_spend(&held.fixtures.database, &task_id).await;
    assert!(spent_after_two > 0, "got {spent_after_two}");

    sqlx::query("UPDATE fleet.tasks SET status = 'cancelled' WHERE id = $1")
        .bind(&task_id)
        .execute(&mut *held.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("cancel task");
    let stopped = plane
        .record_usage_report(
            &held.runner,
            task_run_id,
            task_fence,
            &[line(2, held.now)],
            clock::after(held.now, Duration::from_secs(2)),
        )
        .await
        .expect_err("stopped task must refuse continuation");
    assert_eq!(stopped.code(), error_code::RUN_LOST);
    assert_eq!(
        count_model_lines(&held.fixtures.database, task_run_id).await,
        3
    );

    sqlx::query("UPDATE loops.threads SET fencing_token = fencing_token + 1 WHERE id = $1")
        .bind(&task_id)
        .execute(&mut *held.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("advance task lane fence");
    let fenced = held
        .fixtures
        .commit_alone(
            &held.runs,
            task_run_id,
            &held.runner,
            &[line(3, held.now)],
            clock::after(held.now, Duration::from_secs(3)),
        )
        .await;
    assert!(matches!(fenced, Committed::Fenced { .. }), "{fenced:?}");
    assert_eq!(
        count_model_lines(&held.fixtures.database, task_run_id).await,
        4
    );
    let spent_after_fenced = read_task_model_spend(&held.fixtures.database, &task_id).await;
    assert!(spent_after_fenced > spent_after_two);

    owner.close().await;
    held.fixtures.cleanup().await;
}

async fn assert_missing_turn_cancelled_and_corrupt_posture() {
    let second = seed_held().await;
    let plane = second.fixtures.plane();
    let run_id = &second.issued.run_id;
    let fence = second.fence.as_u64();
    let seq0 = plane
        .record_usage_report(
            &second.runner,
            run_id,
            fence,
            &[line(0, second.now)],
            second.now,
        )
        .await
        .expect("seed seq 0 before deleting turn");
    assert_eq!(seq0, Some(0));

    sqlx::query("DELETE FROM loops.active_turns WHERE id = $1")
        .bind(&second.turn_id)
        .execute(&mut *second.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("delete active turn to exercise turn_exists=false");
    let no_turn = plane
        .record_usage_report(
            &second.runner,
            run_id,
            fence,
            &[line(1, second.now)],
            second.now,
        )
        .await
        .expect("missing turn still returns existing recorded_through");
    assert_eq!(no_turn, Some(0));

    sqlx::query("UPDATE loops.runs SET cancel_requested_at = clock_timestamp() WHERE id = $1")
        .bind(run_id)
        .execute(&mut *second.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("mark run cancelled");
    let cancelled_empty = plane
        .record_usage_report(&second.runner, run_id, fence, &[], second.now)
        .await
        .expect_err("cancelled run refuses empty report");
    assert_eq!(cancelled_empty.code(), error_code::RUN_CANCELLED);

    sqlx::query("UPDATE loops.runs SET posture = 'bogus' WHERE id = $1")
        .bind(run_id)
        .execute(&mut *second.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("corrupt posture");
    let corrupt = plane
        .record_usage_report(
            &second.runner,
            run_id,
            fence,
            &[line(2, second.now)],
            second.now,
        )
        .await
        .expect_err("corrupt posture refused");
    assert_eq!(corrupt.code(), error_code::INTERNAL_DB_QUERY);

    drop(plane);
    second.fixtures.cleanup().await;
}

// Value: protects=usage lines commit before wallet exhaustion or loss refusals,
// non-pool billers drop the held connection cleanly before checking funds,
// missing turns fall back to read_recorded_through_on, and bad run/posture
// inputs roll back cleanly; seam=RunService::record_usage_report against live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_usage_report_commits_before_exhaustion_and_handles_edge_paths() {
    let first = seed_held().await;
    let plane = first.fixtures.plane();
    let run_id = &first.issued.run_id;
    let fence = first.fence.as_u64();

    let unknown = plane
        .record_usage_report(&mint_id(), run_id, fence, &[line(0, first.now)], first.now)
        .await
        .expect_err("unknown runner with lines");
    assert_eq!(unknown.code(), error_code::RUN_NOT_FOUND);

    let recording = Arc::new(RecordingBiller::new());
    recording.fund(&first.tenant, Nanos::from_i64(DEEP_POOL));
    let non_pool_plane = RunService {
        biller: recording,
        ..first.fixtures.plane()
    };
    let via_recording = non_pool_plane
        .record_usage_report(
            &first.runner,
            run_id,
            fence,
            &[line(0, first.now)],
            first.now,
        )
        .await
        .expect("non-pool biller records seq 0");
    assert_eq!(via_recording, Some(0));

    first.fixtures.seed_wallet(&first.tenant, 0).await;
    let exhausted = plane
        .record_usage_report(
            &first.runner,
            run_id,
            fence,
            &[line(1, first.now)],
            first.now,
        )
        .await
        .expect_err("zero wallet refuses continuation");
    assert_eq!(exhausted.code(), error_code::RUN_RENEWAL_NO_CREDITS);
    assert_eq!(count_model_lines(&first.fixtures.database, run_id).await, 2);

    let post_exhaustion = plane
        .record_usage_report(&first.runner, run_id, fence, &[], first.now)
        .await
        .expect_err("exhaustion kills the lane tree");
    assert_eq!(post_exhaustion.code(), error_code::RUN_STALE_FENCING_TOKEN);

    assert_missing_turn_cancelled_and_corrupt_posture().await;

    let third = seed_held().await;
    let third_plane = third.fixtures.plane();
    sqlx::query("UPDATE loops.runs SET status = 'completed' WHERE id = $1")
        .bind(&third.issued.run_id)
        .execute(&mut *third.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("mark run completed");
    let lost_with_lines = third_plane
        .record_usage_report(
            &third.runner,
            &third.issued.run_id,
            third.fence.as_u64(),
            &[line(0, third.now)],
            third.now,
        )
        .await
        .expect_err("completed run refuses continuation");
    assert_eq!(lost_with_lines.code(), error_code::RUN_LOST);
    assert_eq!(
        count_model_lines(&third.fixtures.database, &third.issued.run_id).await,
        1
    );

    drop(non_pool_plane);
    drop(plane);
    first.fixtures.cleanup().await;
    drop(third_plane);
    third.fixtures.cleanup().await;
}
