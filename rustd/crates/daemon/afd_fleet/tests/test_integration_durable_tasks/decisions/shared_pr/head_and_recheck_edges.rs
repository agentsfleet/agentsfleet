//! Edge-case integration tests for `head_refresh_retry` timer handling and
//! `recheck_wait` early-exit / moved-head / settled-wait paths (`head.rs`, `wake.rs`).
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::{clock, id::Uuid7};
use af_wire::durable_task::DurableTaskState;
use afd_cron::{ClaimedTimer, TimerOutcome, TimerType};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{
    DurableTaskReportOwner as _, DurableTaskScope, DurableTasks, HeadRefreshRetryOutcome,
};
use afd_fleet::test_util::github::Server;

use super::fixture::{bind_shared_pr_tasks, enable_task_runner};
use super::recheck_wait_edges::verify_recheck_transitions;
use super::{Case, Decisions, exercise, github_authority};

pub(super) fn fake_timer(
    scope: &DurableTaskScope,
    durable_task_id: Option<Uuid7>,
    timer_type: TimerType,
) -> ClaimedTimer {
    let now = clock::now();
    ClaimedTimer {
        id: mint_id(),
        workspace_id: Some(scope.workspace_id.clone()),
        fleet_id: Some(scope.fleet_id.clone()),
        thread_id: Some(scope.fleet_id.clone()),
        schedule_id: None,
        durable_task_id,
        timer_type,
        prompt: if timer_type == TimerType::WaitRecheck {
            "wait_recheck:1".to_owned()
        } else {
            "recheck".to_owned()
        },
        fire_at: now,
        claimed_at: now,
        exact_timing: true,
        max_iterations: None,
        fired_count: 1,
        daemon: false,
        exhausted: false,
    }
}

/// Change exactly one counter while the live request is in flight. A head-only
/// guard or a check performed solely before HTTP cannot distinguish these waits.
pub(super) fn supersede_during_pull(
    case: &Case,
    server: &Server,
    task: &Uuid7,
    advance_generation: bool,
) {
    let (database, task) = (case.held.fixtures.database.clone(), task.clone());
    server.observe_requests(move |_, path| {
        let (database, task) = (database.clone(), task.clone());
        async move {
            if path.contains("/pulls/") {
                sqlx::query(
                    "UPDATE fleet.tasks SET generation = generation + $2, \
                     wait_state = jsonb_set(wait_state, '{sequence}', to_jsonb($3::bigint)) \
                     WHERE id = $1",
                )
                .bind(task)
                .bind(i64::from(advance_generation))
                .bind(if advance_generation { 1_i64 } else { 2_i64 })
                .execute(&mut *database.acquire().await.expect("replace wait"))
                .await
                .expect("same head, new wait");
            }
        }
    });
}

pub(super) async fn assert_superseded(
    case: &Case,
    tasks: &DurableTasks,
    timer: &ClaimedTimer,
    task: &Uuid7,
    advance_generation: bool,
) {
    assert_eq!(
        tasks.recheck_wait(timer).await.expect("late result"),
        TimerOutcome::CancelledRace
    );
    // No HTTP response is queued for an old sequence or the wrong workspace.
    let mut replay = timer.clone();
    if advance_generation {
        replay.workspace_id = Some(mint_id());
    }
    assert_eq!(
        tasks.recheck_wait(&replay).await.expect("stale timer"),
        TimerOutcome::CancelledRace
    );
    let (state, sequence, checks): (String, i64, i32) = sqlx::query_as(
        "SELECT status, (wait_state->>'sequence')::bigint, jsonb_array_length(wait_state->'checks') \
         FROM fleet.tasks WHERE id = $1 AND wait_cancelled_at IS NULL AND wait_head = target->>'head'",
    )
    .bind(task)
    .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("observer"))
    .await
    .expect("replacement wait is still live");
    assert_eq!(state, "waiting");
    assert_eq!(sequence, if advance_generation { 1 } else { 2 });
    assert_eq!(checks, 0, "stale checks did not replace the fresh snapshot");
}

async fn verify_head_refresh_retry_edges(case: &Case, tasks: &DurableTasks, pr_task_id: &Uuid7) {
    let now = clock::now();
    assert_eq!(
        tasks
            .schedule_head_refresh_retry(case.scope.clone(), mint_id(), now)
            .await
            .expect("missing task"),
        HeadRefreshRetryOutcome::Skipped
    );
    let mut missing_id_timer = fake_timer(&case.scope, None, TimerType::HeadRefreshRetry);
    missing_id_timer.workspace_id = None;
    assert_eq!(
        tasks
            .handle_head_refresh_retry(&missing_id_timer)
            .await
            .expect("missing fields"),
        TimerOutcome::CancelledRace
    );
    let ready_timer = fake_timer(
        &case.scope,
        Some(pr_task_id.clone()),
        TimerType::HeadRefreshRetry,
    );
    assert_eq!(
        tasks
            .handle_head_refresh_retry(&ready_timer)
            .await
            .expect("ready pr wake"),
        TimerOutcome::Fired
    );
    sqlx::query("UPDATE fleet.tasks SET status = $2 WHERE id = $1")
        .bind(pr_task_id)
        .bind(DurableTaskState::Paused.as_str())
        .execute(&mut *case.held.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("pause task");
    assert_eq!(
        tasks
            .schedule_head_refresh_retry(case.scope.clone(), pr_task_id.clone(), now)
            .await
            .expect("paused skip"),
        HeadRefreshRetryOutcome::Skipped
    );
    assert_eq!(
        tasks
            .handle_head_refresh_retry(&ready_timer)
            .await
            .expect("paused cancel race"),
        TimerOutcome::CancelledRace
    );
}

async fn verify_recheck_wait_early_exits(
    case: &Case,
    tasks: &DurableTasks,
    pr_task_id: &Uuid7,
    api_task_id: &Uuid7,
) {
    let no_task_timer = fake_timer(&case.scope, None, TimerType::WaitRecheck);
    assert_eq!(
        tasks
            .recheck_wait(&no_task_timer)
            .await
            .expect("no task id"),
        TimerOutcome::CancelledRace
    );
    let some_timer = fake_timer(
        &case.scope,
        Some(pr_task_id.clone()),
        TimerType::WaitRecheck,
    );
    assert_eq!(
        case.tasks
            .recheck_wait(&some_timer)
            .await
            .expect("no github"),
        TimerOutcome::Fired
    );
    let unknown_timer = fake_timer(&case.scope, Some(mint_id()), TimerType::WaitRecheck);
    assert_eq!(
        tasks
            .recheck_wait(&unknown_timer)
            .await
            .expect("unknown task"),
        TimerOutcome::CancelledRace
    );
    sqlx::query(r#"UPDATE fleet.tasks SET target = '{"kind":"api_only"}'::jsonb WHERE id = $1"#)
        .bind(api_task_id)
        .execute(&mut *case.held.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("set api_only target");
    let api_timer = fake_timer(
        &case.scope,
        Some(api_task_id.clone()),
        TimerType::WaitRecheck,
    );
    assert_eq!(
        tasks.recheck_wait(&api_timer).await.expect("api only"),
        TimerOutcome::CancelledRace
    );
    assert_eq!(
        tasks
            .recheck_wait(&some_timer)
            .await
            .expect("inactive wait"),
        TimerOutcome::CancelledRace
    );
}

#[tokio::test]
async fn test_integration_head_refresh_retry_and_recheck_wait_edge_cases() {
    exercise(head_and_recheck_edges).await;
}

async fn head_and_recheck_edges(case: &Case) {
    let fixture = Decisions::create(case).await;
    enable_task_runner(case, 4).await;
    let [pr_task_id] = bind_shared_pr_tasks(&fixture, &["retry-edge"])
        .await
        .try_into()
        .expect("one PR task");
    let api_case = case.sibling().await;
    let api_fixture = Decisions::create(&api_case).await;
    let api_task_id =
        Uuid7::parse(&api_fixture.bind_goal().await.durable_task_id).expect("api task uuid");

    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;

    verify_head_refresh_retry_edges(case, &tasks, &pr_task_id).await;
    verify_recheck_wait_early_exits(case, &tasks, &pr_task_id, &api_task_id).await;
    verify_recheck_transitions(case, &tasks, &server, &pr_task_id).await;

    server.finish().await;
    api_fixture.model.finish().await.expect("api cleanup");
    fixture.model.finish().await.expect("model cleanup");
}
