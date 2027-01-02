//! `recheck_wait` moved-head, reverted-head, closed-PR, empty-checks, and settled-wake proofs.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use afd_cron::{ClaimedTimer, TimerOutcome, TimerType};
use afd_fleet::durable_task::{DurableTaskRefusal, DurableTasks};
use afd_fleet::test_util::github::Server;
use serde_json::{Value, json};

use super::Case;
use super::fixture::{H0, H1};
use super::head_and_recheck_edges::{assert_superseded, fake_timer, supersede_during_pull};

fn pull_response(state: &str, head: &str, repository: &Value) -> Value {
    json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/pulls/101"},
        "response": {
            "number": 101, "state": state, "merged": false,
            "head": { "sha": head, "ref": "repair", "repo": repository },
            "base": { "sha": H0, "ref": "main", "repo": repository }
        }
    })
}

fn script_checks(server: &Server, head: &str, runs: &Value) {
    let total = runs.as_array().map_or(0, Vec::len);
    server.push(json!({
        "fixture_request": {"method": "GET", "path": format!("/repos/example/linkwarden/commits/{head}/check-runs?filter=latest&per_page=100&page=1")},
        "response": { "total_count": total, "check_runs": runs }
    }));
    server.push(json!({
        "fixture_request": {"method": "GET", "path": format!("/repos/example/linkwarden/commits/{head}/status")},
        "response": {"sha":head, "state":"pending", "total_count":0, "statuses":[]}
    }));
}

async fn arm_waiting_on(case: &Case, pr_task_id: &Uuid7, head: &'static str) {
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
}

async fn read_status(case: &Case, pr_task_id: &Uuid7) -> String {
    sqlx::query_scalar("SELECT status FROM fleet.tasks WHERE id = $1")
        .bind(pr_task_id)
        .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("task status")
}

pub(super) async fn verify_recheck_transitions(
    case: &Case,
    tasks: &DurableTasks,
    server: &Server,
    pr_task_id: &Uuid7,
) {
    let timer = fake_timer(
        &case.scope,
        Some(pr_task_id.clone()),
        TimerType::WaitRecheck,
    );
    let repo = json!({"id": 101, "full_name": "example/linkwarden", "default_branch": "main"});
    verify_moved_head(case, tasks, server, pr_task_id, &timer, &repo).await;
    verify_moved_head_replay_cancels_race(case, tasks, server, pr_task_id, &timer, &repo).await;
    verify_stale_state_stays_retryable(case, tasks, server, pr_task_id, &timer, &repo).await;
    verify_reverted_head_reschedules(case, tasks, server, pr_task_id, &timer, &repo).await;
    verify_target_refusal_blocks(case, tasks, server, pr_task_id, &timer, &repo).await;
    verify_closed_pr_blocks(case, tasks, server, pr_task_id, &timer, &repo).await;
    verify_empty_checks_block(case, tasks, server, pr_task_id, &timer, &repo).await;
    arm_waiting_on(case, pr_task_id, H0).await;
    verify_in_progress_then_settled_wake(tasks, server, &timer, &repo).await;

    // A late pending snapshot, failure or closure must leave a new wait alone.
    for advance_generation in [false, true] {
        supersede_during_pull(case, server, pr_task_id, advance_generation);
        for state in ["in_progress", "completed", "closed", "moved"] {
            arm_waiting_on(case, pr_task_id, H0).await;
            if state == "moved" {
                script_moved_head(server, &repo);
            } else if state == "closed" {
                server.push(pull_response("closed", H0, &repo));
            } else {
                server.push(pull_response("open", H0, &repo));
                let conclusion = (state == "completed").then_some("failure");
                let runs = json!([{"id":77,"name":"ci","app":{"slug":"github-actions"},
                    "head_sha":H0,"status":state,"conclusion":conclusion}]);
                script_checks(server, H0, &runs);
            }
            Box::pin(assert_superseded(
                case,
                tasks,
                &timer,
                pr_task_id,
                advance_generation,
            ))
            .await;
        }
    }
}

fn script_moved_head(server: &Server, repo: &Value) {
    let moved_tree = "3333333333333333333333333333333333333333";
    server.push(pull_response("open", H1, repo));
    server.push(pull_response("open", H1, repo));
    server.push(json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/branches/repair"},
        "response": { "protected": false, "commit": { "sha": H1 } }
    }));
    server.push(json!({
        "fixture_request": {"method": "GET", "path": format!("/repos/example/linkwarden/git/commits/{H1}")},
        "response": { "sha": H1, "tree": { "sha": moved_tree } }
    }));
}

async fn verify_moved_head(
    case: &Case,
    tasks: &DurableTasks,
    server: &Server,
    pr_task_id: &Uuid7,
    timer: &ClaimedTimer,
    repo: &Value,
) {
    arm_waiting_on(case, pr_task_id, H0).await;
    script_moved_head(server, repo);
    assert_eq!(
        tasks.recheck_wait(timer).await.expect("moved head wakes"),
        TimerOutcome::Fired
    );
    let (status, head, cancelled): (String, String, bool) = sqlx::query_as(
        "SELECT status, target->>'head', wait_cancelled_at IS NOT NULL FROM fleet.tasks WHERE id = $1",
    )
    .bind(pr_task_id)
    .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("conn"))
    .await
    .expect("moved head row");
    assert_eq!(
        (status.as_str(), head.as_str(), cancelled),
        ("ready", H1, true)
    );
    sqlx::query(
        "UPDATE fleet.tasks SET target = jsonb_set(target, ARRAY['head'], to_jsonb($2::text)) WHERE id = $1",
    )
    .bind(pr_task_id)
    .bind(H0)
    .execute(&mut *case.held.fixtures.database.acquire().await.expect("conn"))
    .await
    .expect("restore H0 target");
}

async fn verify_moved_head_replay_cancels_race(
    case: &Case,
    tasks: &DurableTasks,
    server: &Server,
    pr_task_id: &Uuid7,
    timer: &ClaimedTimer,
    repo: &Value,
) {
    // Roll generation back by 1 so the moved-head delivery key collides with the already-admitted turn.
    sqlx::query("UPDATE fleet.tasks SET generation = generation - 1 WHERE id = $1")
        .bind(pr_task_id)
        .execute(&mut *case.held.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("rewind generation");
    arm_waiting_on(case, pr_task_id, H0).await;
    script_moved_head(server, repo);
    assert_eq!(
        tasks
            .recheck_wait(timer)
            .await
            .expect("replay cancels race"),
        TimerOutcome::CancelledRace
    );
    assert_eq!(read_status(case, pr_task_id).await, "waiting");
}

async fn verify_stale_state_stays_retryable(
    case: &Case,
    tasks: &DurableTasks,
    server: &Server,
    pr_task_id: &Uuid7,
    timer: &ClaimedTimer,
    repo: &Value,
) {
    arm_waiting_on(case, pr_task_id, H0).await;
    // PR head H1 disagrees with branch head H0 mid-read -> StaleState must stay Err (retryable), never Blocked.
    server.push(pull_response("open", H1, repo));
    server.push(pull_response("open", H1, repo));
    server.push(json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/branches/repair"},
        "response": { "protected": false, "commit": { "sha": H0 } }
    }));
    let err = tasks
        .recheck_wait(timer)
        .await
        .expect_err("stale state must stay retryable");
    assert_eq!(err.code(), DurableTaskRefusal::StaleState.code());
    assert_eq!(read_status(case, pr_task_id).await, "waiting");
}

async fn verify_target_refusal_blocks(
    case: &Case,
    tasks: &DurableTasks,
    server: &Server,
    pr_task_id: &Uuid7,
    timer: &ClaimedTimer,
    repo: &Value,
) {
    arm_waiting_on(case, pr_task_id, H0).await;
    // Pull request number mismatch triggers DurableTaskRefusal::InvalidTarget -> Blocked("target_invalid").
    server.push(json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/pulls/101"},
        "response": {
            "number": 999, "state": "open", "merged": false,
            "head": { "sha": H0, "ref": "repair", "repo": repo },
            "base": { "sha": H0, "ref": "main", "repo": repo }
        }
    }));
    assert_eq!(
        tasks
            .recheck_wait(timer)
            .await
            .expect("invalid target blocks"),
        TimerOutcome::Fired
    );
    assert_eq!(read_status(case, pr_task_id).await, "blocked");
}

async fn verify_reverted_head_reschedules(
    case: &Case,
    tasks: &DurableTasks,
    server: &Server,
    pr_task_id: &Uuid7,
    timer: &ClaimedTimer,
    repo: &Value,
) {
    arm_waiting_on(case, pr_task_id, H0).await;
    // First read observes H1; second live_head read observes revert back to H0 -> RescheduleAt.
    server.push(pull_response("open", H1, repo));
    server.push(pull_response("open", H0, repo));
    server.push(json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/branches/repair"},
        "response": { "protected": false, "commit": { "sha": H0 } }
    }));
    assert!(matches!(
        tasks
            .recheck_wait(timer)
            .await
            .expect("reverted head reschedules"),
        TimerOutcome::RescheduleAt(_)
    ));
    assert_eq!(read_status(case, pr_task_id).await, "waiting");
}

async fn verify_closed_pr_blocks(
    case: &Case,
    tasks: &DurableTasks,
    server: &Server,
    pr_task_id: &Uuid7,
    timer: &ClaimedTimer,
    repo: &Value,
) {
    arm_waiting_on(case, pr_task_id, H0).await;
    server.push(pull_response("closed", H0, repo));
    assert_eq!(
        tasks.recheck_wait(timer).await.expect("closed PR blocks"),
        TimerOutcome::Fired
    );
    assert_eq!(read_status(case, pr_task_id).await, "blocked");
}

async fn verify_empty_checks_block(
    case: &Case,
    tasks: &DurableTasks,
    server: &Server,
    pr_task_id: &Uuid7,
    timer: &ClaimedTimer,
    repo: &Value,
) {
    arm_waiting_on(case, pr_task_id, H0).await;
    let mut empty_timer = timer.clone();
    empty_timer.fired_count = 2;
    server.push(pull_response("open", H0, repo));
    script_checks(server, H0, &json!([]));
    assert!(matches!(
        tasks
            .recheck_wait(&empty_timer)
            .await
            .expect("empty checks keep waiting"),
        TimerOutcome::RescheduleAt(_)
    ));
    assert_eq!(read_status(case, pr_task_id).await, "waiting");
}

async fn verify_in_progress_then_settled_wake(
    tasks: &DurableTasks,
    server: &Server,
    timer: &ClaimedTimer,
    repo: &Value,
) {
    server.push(pull_response("open", H0, repo));
    script_checks(
        server,
        H0,
        &json!([{"id": 76, "name": "ci", "head_sha": H0, "status": "in_progress", "conclusion": null, "app": {"slug": "github-actions"}}]),
    );
    assert!(matches!(
        tasks
            .recheck_wait(timer)
            .await
            .expect("in-progress reschedules"),
        TimerOutcome::RescheduleAt(_)
    ));
    server.push(pull_response("open", H0, repo));
    script_checks(
        server,
        H0,
        &json!([{"id": 77, "name": "ci", "head_sha": H0, "status": "completed", "conclusion": "success", "app": {"slug": "github-actions"}}]),
    );
    assert_eq!(
        tasks
            .recheck_wait(timer)
            .await
            .expect("settled recheck wakes"),
        TimerOutcome::Fired
    );
}
