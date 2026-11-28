//! A task save over the daemon's ceiling is refused and told to the fleet once
//! per streak; the next save that fits says so.

use af_core::error_code;
use af_wire::durable_task::{CheckpointMode, CheckpointPlan, DecisionDurableTaskVersion};
use afd_fleet::{
    durable_task::{DurableTaskLifecycle as _, DurableTasks},
    run::{RunLimits, save_ceilings::SaveCeilings},
};
use serde_json::json;

use super::{
    super::fixture::{Case, exercise, id},
    checkpoint::{complete, input, storage_over, valid},
    fixture::Decisions,
};

/// The size notices of the task's fleet, oldest first.
async fn notices(case: &Case) -> Vec<serde_json::Value> {
    let mut connection = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("notice observer");
    let rows: Vec<sqlx::types::Json<serde_json::Value>> = sqlx::query_scalar(
        "SELECT request_json FROM thread.turns WHERE thread_id = $1 AND kind = 'activity'
         AND request_json ->> 'kind' IN ('save_refused_for_size', 'save_resumed')
         ORDER BY created_at, id",
    )
    .bind(&case.scope.fleet_id)
    .fetch_all(&mut *connection)
    .await
    .expect("read the size notices");
    rows.into_iter()
        .map(|mut row| {
            // The instant is the database's own; its presence is the claim.
            if let Some(object) = row.0.as_object_mut() {
                let at = object.remove("first_refused_at");
                assert!(at.is_none_or(|at| at.is_string()));
            }
            row.0
        })
        .collect()
}

/// A save's mode, the base it overlays, and the head it captures.
type Shape<'a> = (CheckpointMode, Option<String>, &'a str);

async fn refused(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    (mode, base, head): Shape<'_>,
    new_bytes: u64,
) {
    for _ in 0..2 {
        let mut request = input(task, case, mode, base.clone(), head);
        request.new_bytes = new_bytes;
        let failure = tasks
            .plan_checkpoint(case.run(), &valid(request))
            .await
            .expect_err("a save above its ceiling is refused");
        assert_eq!(
            error_code::Coded::code(&failure),
            error_code::DURABLE_TASK_LIMIT_EXHAUSTED
        );
    }
}

async fn saved(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    (mode, base, head): Shape<'_>,
    new_bytes: u64,
) -> CheckpointPlan {
    let mut request = input(task, case, mode, base, head);
    request.new_bytes = new_bytes;
    let plan = tasks
        .plan_checkpoint(case.run(), &valid(request))
        .await
        .expect("a save at its ceiling is planned");
    complete(tasks, case, task, &plan).await
}

// Value: protects=the daemon, not the runner, names a task save's ceilings, and
// the owner hears of a refused streak once; fails_when=plan stops comparing
// new_bytes with the ceiling of its mode, writes a notice per refusal, or the
// commit never writes the resumed notice; why_new=the ceilings had no case;
// seam=the production plan and commit over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_task_save_over_either_ceiling_is_refused_and_told_once_then_resumed() {
    exercise(ceilings).await;
}

async fn ceilings(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    super::steps::durable_tasks_enabled(case, false).await;
    let limits = RunLimits {
        save_ceilings: SaveCeilings {
            task_base: 100,
            task_increment: 50,
            ..SaveCeilings::default()
        },
        ..RunLimits::default()
    };
    let tasks = storage_over(&fixture, case.held.runs.clone().with_limits(limits));
    let task_id = task.durable_task_id.clone();
    let base_head = "0".repeat(40);
    let refusal = |scope: &str, new_bytes: u64, ceiling_bytes: u64| {
        json!({"kind": "save_refused_for_size", "scope": scope, "new_bytes": new_bytes,
               "ceiling_bytes": ceiling_bytes, "durable_task_id": task_id})
    };
    let resumed =
        |scope: &str| json!({"kind": "save_resumed", "scope": scope, "durable_task_id": task_id});

    let base_mode = CheckpointMode::RetainBase;
    refused(&tasks, case, &task, (base_mode, None, &base_head), 101).await;
    assert_eq!(
        notices(case).await,
        [refusal("task_base", 101, 100)],
        "one notice per streak"
    );
    let base = saved(&tasks, case, &task, (base_mode, None, &base_head), 100).await;
    assert_eq!(
        notices(case).await,
        [refusal("task_base", 101, 100), resumed("task_base")],
        "the next save that fits says so"
    );

    let head = "2".repeat(40);
    sqlx::query("UPDATE fleet.durable_tasks SET target = jsonb_set(target, ARRAY['head'], to_jsonb($2::text)), updated_at = now() WHERE id = $1")
        .bind(id(&task_id))
        .bind(&head)
        .execute(&mut *case.held.fixtures.database.acquire().await.expect("observer"))
        .await
        .expect("simulate the already confirmed publication head");
    let delta = (
        CheckpointMode::Incremental,
        base.base_id.clone(),
        head.as_str(),
    );
    refused(&tasks, case, &task, delta.clone(), 51).await;
    saved(&tasks, case, &task, delta, 50).await;
    assert_eq!(
        notices(case).await,
        [
            refusal("task_base", 101, 100),
            resumed("task_base"),
            refusal("task_increment", 51, 50),
            resumed("task_increment"),
        ],
        "an increment is its own streak"
    );
    fixture.model.finish().await.expect("model cleanup");
}
