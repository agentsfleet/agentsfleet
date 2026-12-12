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
use serde_json::json;

use super::fixture::{H0, H1, bind_shared_pr_tasks, enable_task_runner};
use super::{Case, Decisions, exercise, github_authority};

fn fake_timer(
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
        prompt: "recheck".to_owned(),
        fire_at: now,
        claimed_at: now,
        exact_timing: true,
        max_iterations: None,
        fired_count: 1,
        daemon: false,
        exhausted: false,
    }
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

async fn verify_recheck_moved_head_and_settled_wake(
    case: &Case,
    tasks: &DurableTasks,
    server: &Server,
    pr_task_id: &Uuid7,
) {
    let arm_wait = async |head: &'static str| {
        let mut conn = case.held.fixtures.database.acquire().await.expect("conn");
        sqlx::query(
            "UPDATE fleet.tasks \
             SET status = $2, wait_head = $3, \
                 wait_state = jsonb_build_object('sequence', 1, 'checks', '[]'::jsonb, 'updated_at', now()::timestamptz(3)), \
                 wait_cancelled_at = NULL \
             WHERE id = $1",
        )
        .bind(pr_task_id)
        .bind(DurableTaskState::Waiting.as_str())
        .bind(head)
        .execute(&mut *conn)
        .await
        .expect("arm waiting state");
    };

    let some_timer = fake_timer(
        &case.scope,
        Some(pr_task_id.clone()),
        TimerType::WaitRecheck,
    );
    arm_wait(H0).await;
    let repository = json!({"id": 101, "full_name": "example/linkwarden"});
    server.push(json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/pulls/101"},
        "response": {
            "number": 101,
            "state": "open",
            "merged": false,
            "head": { "sha": H1, "ref": "repair", "repo": repository },
            "base": { "sha": H0, "ref": "main", "repo": repository }
        }
    }));
    assert_eq!(
        tasks
            .recheck_wait(&some_timer)
            .await
            .expect("moved head clears wait"),
        TimerOutcome::Fired
    );
    let cancelled: bool =
        sqlx::query_scalar("SELECT wait_cancelled_at IS NOT NULL FROM fleet.tasks WHERE id = $1")
            .bind(pr_task_id)
            .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("conn"))
            .await
            .expect("wait cancelled");
    assert!(cancelled, "moved head must clear the stale wait");
    arm_wait(H0).await;
    verify_recheck_in_progress_then_settled_wake(tasks, server, &some_timer, &repository).await;
}

async fn verify_recheck_in_progress_then_settled_wake(
    tasks: &DurableTasks,
    server: &Server,
    some_timer: &ClaimedTimer,
    repository: &serde_json::Value,
) {
    // Re-arm on H0 with an in-progress check first -> `wait_settled == false` (`wake.rs:244`).
    server.push(json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/pulls/101"},
        "response": {
            "number": 101,
            "state": "open",
            "merged": false,
            "head": { "sha": H0, "ref": "repair", "repo": repository },
            "base": { "sha": H0, "ref": "main", "repo": repository }
        }
    }));
    server.push(json!({
        "fixture_request": {"method": "GET", "path": format!("/repos/example/linkwarden/commits/{H0}/check-runs?filter=latest&per_page=100")},
        "response": {
            "total_count": 1,
            "check_runs": [{
                "id": 76,
                "name": "ci",
                "head_sha": H0,
                "status": "in_progress",
                "conclusion": null,
                "app": { "slug": "github-actions" }
            }]
        }
    }));
    assert_eq!(
        tasks
            .recheck_wait(some_timer)
            .await
            .expect("in-progress recheck stays waiting"),
        TimerOutcome::Fired
    );

    // Let GitHub report settled checks -> wakes task and cancels timer (`wake.rs:242`).
    server.push(json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/pulls/101"},
        "response": {
            "number": 101,
            "state": "open",
            "merged": false,
            "head": { "sha": H0, "ref": "repair", "repo": repository },
            "base": { "sha": H0, "ref": "main", "repo": repository }
        }
    }));
    server.push(json!({
        "fixture_request": {"method": "GET", "path": format!("/repos/example/linkwarden/commits/{H0}/check-runs?filter=latest&per_page=100")},
        "response": {
            "total_count": 1,
            "check_runs": [{
                "id": 77,
                "name": "ci",
                "head_sha": H0,
                "status": "completed",
                "conclusion": "success",
                "app": { "slug": "github-actions" }
            }]
        }
    }));
    assert_eq!(
        tasks
            .recheck_wait(some_timer)
            .await
            .expect("settled recheck wakes"),
        TimerOutcome::Fired
    );
}

#[tokio::test]
async fn integration_head_refresh_retry_and_recheck_wait_edge_cases() {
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
    verify_recheck_moved_head_and_settled_wake(case, &tasks, &server, &pr_task_id).await;

    server.finish().await;
    api_fixture.model.finish().await.expect("api cleanup");
    fixture.model.finish().await.expect("model cleanup");
}
