//! Durable-task lock ordering, spend accounting, and cancellation proofs for
//! mid-run usage reporting.

use std::borrow::Cow;
use std::time::Duration;

use af_core::{clock, error_code, etag::sha256_hex, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::decision::{DecisionQuestion, NamedQuestion, NoulCriteria};
use af_wire::runner::{HeartbeatRequest, HostFacts, ParkedFleets};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::statements;
use afd_fleet::durable_task::{
    DurableTaskDependencies, DurableTaskLifecycle as _, DurableTaskRun, DurableTasks,
    PreparedDurableTask, PreparedPlan,
};
use afd_fleet::run::{Committed, RunService};
use afd_turns::Turns;
use serde_json::json;

use super::{count_model_lines, line, measure_usage_report};
use crate::report_seed::{Held, held_turn};
use crate::support::Fixtures;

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
