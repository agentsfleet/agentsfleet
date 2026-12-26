//! Two tasks starting on one pull-request head share the repository base the
//! first one saves, the save wakes the runner waiting on it, and a base whose
//! saver ran out of time or died holds nobody.

use std::{sync::Arc, time::Duration};

use af_core::{error_code, etag::sha256_hex, id::Uuid7};
use af_crypto::checkpoint_digest;
use af_wire::durable_task::{
    CheckpointCommitInput, CheckpointMode, CheckpointPage, CheckpointPageInput, CheckpointPlan,
    CheckpointPlanInput, DecisionDurableTaskVersion,
};
use afd_bus::{Command, Received, Subject};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTasks};
use afd_fleet::test_util::github::{Server, script_head_check};

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        checkpoint::{input, storage, valid},
        fixture::Decisions,
        github_authority,
    },
    fixture::{
        H0, IssuedTaskRun, assign_task, bind_shared_pr_tasks, enable_task_runner, settle_chat_run,
    },
};

/// Tasks A and B of one fleet start on head `H0`: A plans the base, B is told
/// it is pending, A saves it, and B's same plan then reuses A's base.
#[tokio::test]
async fn test_integration_two_tasks_starting_on_one_head_share_its_base() {
    exercise(share).await;
}

async fn share(case: &Case) {
    let (fixture, server, [run_a, run_b]) = Box::pin(two_runs(case)).await;
    let tasks = storage(&fixture);

    let planned_a = plan(&tasks, case, &run_a, base_request(case, &run_a))
        .await
        .expect("A allocates the base");
    let base_a = planned_a
        .base_id
        .clone()
        .expect("a base capture has a base");
    let request_b = base_request(case, &run_b);
    let pending = plan(&tasks, case, &run_b, request_b.clone())
        .await
        .expect_err("B's base is still being saved");
    assert_eq!(pending.code(), error_code::DURABLE_TASK_BASE_PENDING);

    let saved_a = save(&tasks, case, &run_a, &planned_a)
        .await
        .expect("A saves the base");
    let reused = plan(&tasks, case, &run_b, request_b)
        .await
        .expect("B plans the same operation again");
    assert_eq!(reused.base_id.as_deref(), Some(base_a.as_str()));
    assert_eq!(reused.manifest_root, saved_a.manifest_root);
    assert_eq!(
        reused.page_ids, planned_a.page_ids,
        "A's pages, not new ones"
    );
    assert_eq!(live_bases(case).await, 1, "one base serves both tasks");

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

// Value: protects=a task waiting on another task's base plans again as soon
// as that base is saved, not at its next back-off pause; fails_when=the base
// commit publishes nothing, publishes before it commits, or the pending
// refusal itself wakes the runner; why_new=item 4 of M266_003 §1 carries the
// wake on the runner's own connection; seam=the production plan and commit
// verbs over live Postgres and NATS.
#[tokio::test]
async fn test_integration_a_saved_base_wakes_the_runner_waiting_on_it() {
    exercise(wake).await;
}

async fn wake(case: &Case) {
    let (fixture, server, [run_a, run_b]) = Box::pin(two_runs(case)).await;
    let tasks = storage(&fixture);
    let mut commands = case
        .held
        .fixtures
        .bus()
        .subscribe(&Subject::RunnerCommand(case.held.runner.clone()))
        .await
        .expect("subscribe to the runner's commands");

    let planned_a = plan(&tasks, case, &run_a, base_request(case, &run_a))
        .await
        .expect("A allocates the base");
    let pending = plan(&tasks, case, &run_b, base_request(case, &run_b))
        .await
        .expect_err("B's base is still being saved");
    assert_eq!(pending.code(), error_code::DURABLE_TASK_BASE_PENDING);
    save(&tasks, case, &run_a, &planned_a)
        .await
        .expect("A saves the base");

    // The first command the runner hears is the wake: the refusal sent none.
    let received = tokio::time::timeout(Duration::from_secs(2), commands.recv())
        .await
        .expect("the wake is published with the commit")
        .expect("a command frame");
    let command = match received {
        Received::Message(message) => serde_json::from_str::<Command>(&message.payload).ok(),
        _ => None,
    };
    assert_eq!(command, Some(Command::BaseReady));

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

/// A's base plan outlives its transfer window unsaved: B's plan retires that
/// base and allocates its own, and A can no longer save over the retired one.
#[tokio::test]
async fn test_integration_a_base_whose_saver_ran_out_of_time_holds_no_other_task() {
    exercise(lapsed_saver).await;
}

async fn lapsed_saver(case: &Case) {
    let (fixture, server, [run_a, run_b]) = Box::pin(two_runs(case)).await;
    let tasks = storage(&fixture);
    let planned_a = plan(&tasks, case, &run_a, base_request(case, &run_a))
        .await
        .expect("A allocates the base");
    let base_a = id(planned_a.base_id.as_deref().expect("a base"));
    set(
        case,
        "UPDATE runner.checkpoints SET expires_at = now() - interval '1 minute' WHERE id = $1",
        &id(&planned_a.checkpoint_id),
    )
    .await;

    let planned_b = plan(&tasks, case, &run_b, base_request(case, &run_b))
        .await
        .expect("B is not held by an expired plan");
    let base_b = planned_b.base_id.clone().expect("B's own base");
    assert_ne!(base_b, base_a.to_string(), "B allocates a fresh base");
    assert!(retired(case, &base_a).await, "A's unsaved base is retired");
    assert_eq!(live_bases(case).await, 1, "only B's base is live");
    let late = save(&tasks, case, &run_a, &planned_a)
        .await
        .expect_err("an expired plan cannot publish");
    assert_eq!(late.code(), error_code::DURABLE_TASK_STALE_STATE);

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

/// A's run loses its heartbeat with the base unsaved: B's plan retires that base
/// at once, inside A's transfer window, and allocates its own.
#[tokio::test]
async fn test_integration_a_base_whose_saver_died_holds_no_other_task() {
    exercise(dead_saver).await;
}

async fn dead_saver(case: &Case) {
    let lapse = "UPDATE loops.runs SET run_expires_at = now() - interval '1 minute' WHERE id = $1";
    saver_gone(case, lapse).await;
}

/// A's run settled with the base unsaved: B's plan retires that base too.
#[tokio::test]
async fn test_integration_a_base_whose_saver_settled_holds_no_other_task() {
    exercise(settled_saver).await;
}

async fn settled_saver(case: &Case) {
    saver_gone(
        case,
        "UPDATE loops.runs SET status = 'reported' WHERE id = $1",
    )
    .await;
}

/// A allocates the base, `gone` ends A's run, and B then plans its own.
async fn saver_gone(case: &Case, gone: &'static str) {
    let (fixture, server, [run_a, run_b]) = Box::pin(two_runs(case)).await;
    let tasks = storage(&fixture);
    let planned_a = plan(&tasks, case, &run_a, base_request(case, &run_a))
        .await
        .expect("A allocates the base");
    let base_a = id(planned_a.base_id.as_deref().expect("a base"));
    set(case, gone, &run_a.run_id).await;

    let planned_b = plan(&tasks, case, &run_b, base_request(case, &run_b))
        .await
        .expect("B is not held by a saver that is gone");
    let base_b = planned_b.base_id.clone().expect("B's own base");
    assert_ne!(base_b, base_a.to_string(), "B allocates a fresh base");
    assert!(retired(case, &base_a).await, "A's unsaved base is retired");
    assert_eq!(live_bases(case).await, 1, "only B's base is live");

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

/// A's base is retired under it while A's run and window still stand: its
/// save is refused whole, so no checkpoint is published over a retired base.
#[tokio::test]
async fn test_integration_a_save_over_a_retired_base_is_refused() {
    exercise(retired_under_saver).await;
}

async fn retired_under_saver(case: &Case) {
    let (fixture, server, [run_a, _run_b]) = Box::pin(two_runs(case)).await;
    let tasks = storage(&fixture);
    let planned_a = plan(&tasks, case, &run_a, base_request(case, &run_a))
        .await
        .expect("A allocates the base");
    set(
        case,
        "UPDATE runner.checkpoint_bases SET retired_at = now() WHERE id = $1",
        &id(planned_a.base_id.as_deref().expect("a base")),
    )
    .await;

    let refused = save(&tasks, case, &run_a, &planned_a)
        .await
        .expect_err("nothing is saved over a retired base");
    assert_eq!(refused.code(), error_code::DURABLE_TASK_STALE_STATE);
    let published: bool =
        sqlx::query_scalar("SELECT ready_at IS NOT NULL FROM runner.checkpoints WHERE id = $1")
            .bind(id(&planned_a.checkpoint_id))
            .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("db"))
            .await
            .expect("read A's checkpoint");
    assert!(!published, "A's checkpoint stays unpublished");

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

/// Runs `statement` on the one row `row` names.
async fn set(case: &Case, statement: &'static str, row: &Uuid7) {
    let changed = sqlx::query(statement)
        .bind(row)
        .execute(&mut *case.held.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("the fixture statement runs");
    assert_eq!(changed.rows_affected(), 1, "{statement}");
}

/// Two `pull-request` tasks of the fixture fleet, both assigned on `H0`.
pub(super) async fn two_runs(case: &Case) -> (Decisions<'_>, Server, [IssuedTaskRun; 2]) {
    let fixture = Decisions::create(case).await;
    let _default = crate::test_integration_run_gates::seed::seed_provider_resolution(
        &case.held.fixtures,
        &case.held.fleet,
    )
    .await;
    enable_task_runner(case, 4).await;
    let [task_a, task_b] = bind_shared_pr_tasks(&fixture, &["base-a", "base-b"])
        .await
        .try_into()
        .expect("two shared-PR tasks");
    let server = Server::start(vec![]).await;
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(github_authority::tasks(&fixture, &server).await));
    settle_chat_run(&plane, case).await;
    script_head_check(&server, H0);
    let first = assign_task(&plane, case).await.expect("a task assigned");
    script_head_check(&server, H0);
    let second = assign_task(&plane, case).await.expect("the other assigned");
    // The two tasks are bound in one millisecond, so either is assigned first.
    let mut runs = [first, second];
    runs.sort_by_key(|run| run.task.durable_task_id != task_a.as_str());
    assert_eq!(runs[0].task.durable_task_id, task_a.as_str());
    assert_eq!(runs[1].task.durable_task_id, task_b.as_str());
    (fixture, server, runs)
}

pub(super) fn version(run: &IssuedTaskRun) -> DecisionDurableTaskVersion {
    DecisionDurableTaskVersion {
        durable_task_id: run.task.durable_task_id.to_string(),
        generation: run.task.generation,
    }
}

/// A base capture of `H0` by `run`, as a runner starting the task sends it.
pub(super) fn base_request(case: &Case, run: &IssuedTaskRun) -> CheckpointPlanInput {
    let mut request = input(&version(run), case, CheckpointMode::RetainBase, None, H0);
    request.fencing_token = run.fence;
    request
}

pub(super) async fn plan(
    tasks: &DurableTasks,
    case: &Case,
    run: &IssuedTaskRun,
    request: CheckpointPlanInput,
) -> afd_fleet::Result<CheckpointPlan> {
    tasks
        .plan_checkpoint(run.durable_run(&case.held.runner), &valid(request))
        .await
}

/// Freezes `plan`'s one empty page and commits it under `run`.
pub(super) async fn save(
    tasks: &DurableTasks,
    case: &Case,
    run: &IssuedTaskRun,
    plan: &CheckpointPlan,
) -> afd_fleet::Result<CheckpointPlan> {
    let contents = CheckpointPage {
        page_number: 0,
        entries: vec![],
        history_objects: vec![],
        cache_trimmed: false,
    };
    let digest = sha256_hex(&serde_json::to_vec(&contents).expect("page JSON"));
    let page = plan.page_ids.first().expect("one allocated page");
    let checkpoint = id(&plan.checkpoint_id);
    let owner = run.durable_run(&case.held.runner);
    tasks
        .write_checkpoint_page(
            owner,
            &checkpoint,
            &id(page),
            &valid(CheckpointPageInput {
                fencing_token: run.fence,
                durable_task: version(run),
                pin_id: plan.pin.id.clone(),
                digest: digest.clone(),
                contents,
            }),
        )
        .await?;
    let commit = CheckpointCommitInput {
        fencing_token: run.fence,
        durable_task: version(run),
        pin_id: plan.pin.id.clone(),
        manifest_root: checkpoint_digest::manifest_root([(page.as_str(), digest.as_str())]),
        history_digest: checkpoint_digest::history_root([]),
        covered_input_sequence: 0,
        effect_watermark: 0,
        uploaded: Vec::new(),
    };
    tasks
        .commit_checkpoint(owner, &checkpoint, &valid(commit))
        .await
}

async fn live_bases(case: &Case) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM runner.checkpoint_bases WHERE workspace_id = $1 AND retired_at IS NULL",
    )
    .bind(&case.scope.workspace_id)
    .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("count live bases")
}

async fn retired(case: &Case, base: &Uuid7) -> bool {
    sqlx::query_scalar("SELECT retired_at IS NOT NULL FROM runner.checkpoint_bases WHERE id = $1")
        .bind(base)
        .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("read A's base")
}
