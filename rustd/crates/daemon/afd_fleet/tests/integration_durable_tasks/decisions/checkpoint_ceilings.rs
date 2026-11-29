//! A task save is charged the chunks it must upload: a registration that
//! carries it past its ceiling is refused and told to the fleet once per
//! streak, the next save that fits says so, and a save naming a large
//! workspace the bucket already holds is not refused at all.

use af_core::{error_code, etag::sha256_hex};
use af_wire::durable_task::{
    CheckpointCipher, CheckpointMode, CheckpointObjectStatus, CheckpointObjectsInput,
    CheckpointObjectsPage, CheckpointPlaintext, CheckpointPlan, DecisionDurableTaskVersion,
};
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

/// What a chunk of `size` plaintext bytes is charged when it is registered.
fn charged(size: u64) -> u64 {
    af_chunk_store::stored_ceiling(size, CheckpointCipher::default())
}

/// A chunk descriptor named `label`, `size` bytes long; no bytes are uploaded.
fn chunk(label: &str, size: u64) -> CheckpointPlaintext {
    CheckpointPlaintext {
        sha256: sha256_hex(label.as_bytes()),
        size,
        kind: "history".into(),
    }
}

/// The size notices of the task's fleet, oldest first.
async fn notices(case: &Case) -> Vec<serde_json::Value> {
    let rows: Vec<sqlx::types::Json<serde_json::Value>> = sqlx::query_scalar(
        "SELECT request_json FROM thread.turns WHERE thread_id = $1 AND kind = 'activity'
         AND request_json ->> 'kind' IN ('save_refused_for_size', 'save_resumed')
         ORDER BY created_at, id",
    )
    .bind(&case.scope.fleet_id)
    .fetch_all(&mut *observer(case).await)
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

async fn observer(case: &Case) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
    case.held
        .fixtures
        .database
        .acquire()
        .await
        .expect("scenario observer")
}

/// A save's mode, the base it overlays, and the head it captures.
type Shape<'a> = (CheckpointMode, Option<String>, Option<&'a str>);

/// Plans a save declaring `declared` bytes: the runner's whole catalog.
async fn planned(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    (mode, base, head): Shape<'_>,
    declared: u64,
) -> CheckpointPlan {
    let mut request = input(task, case, mode, base, head.unwrap_or_default());
    request.commit_oid = head.map(str::to_owned);
    request.new_bytes = declared;
    tasks
        .plan_checkpoint(case.run(), &valid(request))
        .await
        .expect("a plan is never refused for what it declares")
}

async fn register(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    objects: Vec<CheckpointPlaintext>,
) -> afd_fleet::Result<CheckpointObjectsPage> {
    tasks
        .register_checkpoint_objects(
            case.run(),
            &id(&plan.checkpoint_id),
            &valid(CheckpointObjectsInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: plan.pin.id.clone(),
                objects,
            }),
        )
        .await
}

/// Registers `size` bytes of new content twice, each on a plan of its own as
/// a runner's next boundary makes one, and is refused both times. A refusal
/// ends its plan and releases its pin, so the next plan is made at once.
async fn refused(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    shape: Shape<'_>,
    size: u64,
) {
    for attempt in ["first", "second"] {
        let plan = planned(tasks, case, task, shape.clone(), charged(size)).await;
        let failure = register(tasks, case, task, &plan, vec![chunk(attempt, size)])
            .await
            .expect_err("new content above the ceiling is refused");
        assert_eq!(
            error_code::Coded::code(&failure),
            error_code::DURABLE_TASK_LIMIT_EXHAUSTED
        );
        let ended: (bool, bool) = sqlx::query_as(
            "SELECT c.abandoned_at IS NOT NULL, p.released_at IS NOT NULL
             FROM runner.checkpoints c JOIN runner.checkpoint_pins p ON p.checkpoint_id = c.id
             WHERE c.id = $1 AND p.id = $2",
        )
        .bind(id(&plan.checkpoint_id))
        .bind(id(&plan.pin.id))
        .fetch_one(&mut *observer(case).await)
        .await
        .expect("read the refused plan and its writer pin");
        assert_eq!(
            ended,
            (true, true),
            "the refused plan is abandoned and its pin released"
        );
    }
}

/// Saves a fresh plan that registers nothing new.
async fn saved(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    shape: Shape<'_>,
) -> CheckpointPlan {
    let plan = planned(tasks, case, task, shape, u64::MAX / 2).await;
    complete(tasks, case, task, &plan).await
}

/// The task's pull request head moves to `head`, as a confirmed publication
/// leaves it.
async fn published(case: &Case, task: &DecisionDurableTaskVersion, head: &str) {
    sqlx::query("UPDATE fleet.durable_tasks SET target = jsonb_set(target, ARRAY['head'], to_jsonb($2::text)), updated_at = now() WHERE id = $1")
        .bind(id(&task.durable_task_id))
        .bind(head)
        .execute(&mut *observer(case).await)
        .await
        .expect("simulate the already confirmed publication head");
}

fn limited(fixture: &Decisions<'_>, task_base: u64, task_increment: u64) -> DurableTasks {
    let limits = RunLimits {
        save_ceilings: SaveCeilings {
            task_base,
            task_increment,
            ..SaveCeilings::default()
        },
        ..RunLimits::default()
    };
    storage_over(fixture, fixture.case.held.runs.clone().with_limits(limits))
}

// Value: protects=the daemon, not the runner, names a task save's ceilings,
// charges each registration the chunks it must presign, and the owner hears
// of a refused streak once; fails_when=registration stops comparing the save's
// new bytes with the ceiling of its mode, writes a notice per refusal, or the
// commit never writes the resumed notice; why_new=the ceilings moved from the
// declared plan to registration; seam=the production plan, registration and
// commit over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_task_save_over_either_ceiling_is_refused_and_told_once_then_resumed() {
    exercise(ceilings).await;
}

async fn ceilings(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    super::steps::durable_tasks_enabled(case, false).await;
    let tasks = limited(&fixture, charged(100), charged(50));
    let task_id = task.durable_task_id.clone();
    let base_head = "0".repeat(40);
    let refusal = |scope: &str, size: u64, ceiling: u64| {
        json!({"kind": "save_refused_for_size", "scope": scope, "new_bytes": charged(size),
               "ceiling_bytes": charged(ceiling), "durable_task_id": task_id})
    };
    let resumed =
        |scope: &str| json!({"kind": "save_resumed", "scope": scope, "durable_task_id": task_id});

    let base_shape = (CheckpointMode::RetainBase, None, Some(base_head.as_str()));
    refused(&tasks, case, &task, base_shape.clone(), 101).await;
    assert_eq!(
        notices(case).await,
        [refusal("task_base", 101, 100)],
        "one notice per streak"
    );
    let base = saved(&tasks, case, &task, base_shape).await;
    assert_eq!(
        notices(case).await,
        [refusal("task_base", 101, 100), resumed("task_base")],
        "the next save that fits says so"
    );

    let head = "2".repeat(40);
    published(case, &task, &head).await;
    let delta = (
        CheckpointMode::Incremental,
        base.base_id.clone(),
        Some(head.as_str()),
    );
    refused(&tasks, case, &task, delta.clone(), 51).await;
    saved(&tasks, case, &task, delta).await;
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

// Value: protects=a save declaring a workspace far past its ceiling, whose
// chunks the bucket already holds, is charged only the chunk it adds;
// fails_when=the plan refuses the declared catalog, or registration charges a
// stored chunk again; why_new=a run's first task save has no lineage and
// declares its whole catalog, and was refused and left the task Blocked;
// seam=the production plan and registration over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_save_naming_a_large_unchanged_workspace_is_not_refused() {
    exercise(unchanged).await;
}

async fn unchanged(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    super::steps::durable_tasks_enabled(case, false).await;
    sqlx::query(
        "UPDATE fleet.durable_tasks SET target = '{\"kind\":\"api_only\"}'::jsonb WHERE id = $1",
    )
    .bind(id(&task.durable_task_id))
    .execute(&mut *observer(case).await)
    .await
    .expect("the task becomes API-only");
    let delta = (CheckpointMode::Incremental, None, None);
    let large = 1024 * 1024;
    let stored = chunk("the workspace the bucket holds", large);
    let wide = limited(&fixture, charged(large), charged(large));
    let earlier = planned(&wide, case, &task, delta.clone(), charged(large)).await;
    register(&wide, case, &task, &earlier, vec![stored.clone()])
        .await
        .expect("an earlier save registers the workspace");
    let verified = sqlx::query(
        "UPDATE runner.checkpoint_objects SET ciphertext_digest = repeat('a', 64),
         ciphertext_length = accounted_bytes, verified_at = clock_timestamp(), updated_at = now()
         WHERE owner_checkpoint_id = $1",
    )
    .bind(id(&earlier.checkpoint_id))
    .execute(&mut *observer(case).await)
    .await
    .expect("the earlier save's upload is verified");
    assert_eq!(verified.rows_affected(), 1);
    // A task holds one pending capture, so the earlier save commits before
    // the next is planned; its verified chunk stays stored.
    complete(&wide, case, &task, &earlier).await;

    let tight = limited(&fixture, charged(10), charged(10));
    let catalog = charged(large) + charged(10);
    let plan = planned(&tight, case, &task, delta, catalog).await;
    let page = register(&tight, case, &task, &plan, vec![stored, chunk("new", 10)])
        .await
        .expect("a save charged only its new chunk fits");
    let statuses: Vec<_> = page.items.iter().map(|object| &object.status).collect();
    assert!(matches!(
        statuses.as_slice(),
        [
            CheckpointObjectStatus::Reused,
            CheckpointObjectStatus::Missing
        ]
    ));
    assert_eq!(notices(case).await, Vec::<serde_json::Value>::new());
    fixture.model.finish().await.expect("model cleanup");
}
