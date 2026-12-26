//! Dimension 4.5 — PR check aggregation avoids `used_runs` thrashing and out-of-tx
//! `wait_recheck` recovers dropped webhooks with zero DB pool connection held during
//! GitHub HTTP (`CNX`, `M266_001` §4).

use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use std::time::Duration;

use af_core::{clock, id::Uuid7};
use af_wire::durable_task::DurableTaskState;
use afd_cron::timer::claim::claim_batch;
use afd_fleet::durable_task::{
    DeliveredCheck, DurableTaskCheck, DurableTaskLifecycle as _, DurableTasks,
};
use afd_fleet::test_util::github::Server;
use jiff_sqlx::ToSqlx as _;
use serde_json::json;

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        fixture::Decisions,
        github_authority, publication_refusal,
    },
    capture, completed,
    support::decision,
};

const HEAD: &str = "0000000000000000000000000000000000000000";

fn push_pr_checks(server: &Server, checks: &[(&str, u64, &str, Option<&str>)]) {
    let repository = json!({"id": 101, "full_name": "example/linkwarden"});
    server.push(json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/pulls/101"},
        "response": {
            "number": 101,
            "state": "open",
            "merged": false,
            "head": {"sha": HEAD, "ref": "repair", "repo": repository},
            "base": {"sha": HEAD, "ref": "main", "repo": repository}
        }
    }));
    let runs: Vec<_> = checks
        .iter()
        .map(|(name, cid, status, conclusion)| {
            json!({
                "id": cid,
                "name": name,
                "app": {"slug": "github-actions"},
                "head_sha": HEAD,
                "status": status,
                "conclusion": conclusion
            })
        })
        .collect();
    server.push(json!({
        "fixture_request": {
            "method": "GET",
            "path": format!("/repos/example/linkwarden/commits/{HEAD}/check-runs?filter=latest&per_page=100&page=1")
        },
        "response": {"total_count": runs.len(), "check_runs": runs}
    }));
}

async fn read_task_wait_state(case: &Case, task: &Uuid7) -> (String, i32, i64, i64) {
    let db = &case.held.fixtures.database;
    let mut conn = db.acquire().await.expect("observer");
    sqlx::query_as(
        "SELECT status, used_runs, \
         (SELECT count(*) FROM loops.timers WHERE durable_task_id = $1 \
          AND timer_type = 'wait_recheck' AND cancelled_at IS NULL AND fired_at IS NULL), \
         (SELECT count(*) FROM jsonb_array_elements(COALESCE(wait_state->'checks', '[]'::jsonb)) elem \
          WHERE elem->>'status' = 'completed') \
         FROM fleet.tasks WHERE id = $1",
    )
    .bind(task)
    .fetch_one(&mut *conn)
    .await
    .expect("read task wait state")
}

async fn read_armed_ids(case: &Case, task: &Uuid7) -> (u64, u64) {
    let mut conn = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("observer");
    let (repo, install): (i64, i64) = sqlx::query_as(
        "SELECT (target->>'repository_id')::bigint, (target->>'installation_id')::bigint \
         FROM fleet.tasks WHERE id = $1",
    )
    .bind(task)
    .fetch_one(&mut *conn)
    .await
    .expect("read armed repository and installation ids");
    (
        u64::try_from(repo).expect("repository_id fits u64"),
        u64::try_from(install).expect("installation_id fits u64"),
    )
}

#[tokio::test]
async fn test_integration_pr_wait_aggregates_checks_and_recovers_out_of_tx() {
    exercise(async |case| Box::pin(verify_aggregation_and_out_of_tx_recheck(case)).await).await;
}

async fn verify_aggregation_and_out_of_tx_recheck(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks: DurableTasks = github_authority::tasks(&fixture, &server).await;
    let _target = publication_refusal::prepared(case, task.clone()).await;
    let (checkpoint, _saved) = capture(&fixture, &task).await;
    let semantic = decision(&fixture, task.clone(), &checkpoint).await;
    let durable_task = id(&semantic.durable_task.durable_task_id);

    // Arm wait with 3 in-progress checks (read once at prepare, once at post-arm recheck).
    let three_pending = [
        ("ci-build", 101u64, "in_progress", None),
        ("ci-unit", 102u64, "in_progress", None),
        ("ci-lint", 103u64, "in_progress", None),
    ];
    push_pr_checks(&server, &three_pending);
    push_pr_checks(&server, &three_pending);
    assert_eq!(
        completed(case, &tasks, semantic).await,
        DurableTaskState::Waiting
    );
    let (status, initial_runs, recheck_timers, completed_0) =
        read_task_wait_state(case, &durable_task).await;
    assert_eq!(status, "waiting");
    assert_eq!(
        recheck_timers, 1,
        "arming a wait must schedule a wait_recheck timer"
    );
    assert_eq!(completed_0, 0, "all 3 checks start in_progress");
    let (repository_id, installation_id) = read_armed_ids(case, &durable_task).await;

    // Deliver 1 of 3 passing checks -> must stay Waiting without waking or bumping used_runs.
    let woken_first = tasks
        .wake_on_check(&DurableTaskCheck {
            workspace_id: &case.held.acquired.opened.tenant_id,
            installation_id,
            repository_id,
            head: HEAD,
            delivery: "delivery-ci-build-pass",
            check: Some(DeliveredCheck {
                id: 101,
                name: "ci-build",
                app: "github-actions",
                status: "completed",
                conclusion: Some("success"),
            }),
        })
        .await
        .expect("deliver 1 of 3 passing checks");
    assert_eq!(woken_first, 0, "1 of 3 passing checks must not wake task");
    let (status, runs_after_1, _, completed_1) = read_task_wait_state(case, &durable_task).await;
    assert_eq!(status, "waiting");
    assert_eq!(runs_after_1, initial_runs, "used_runs unchanged");
    assert_eq!(
        completed_1, 1,
        "wait_checks aggregated first completed check"
    );

    // Deliver 2 of 3 passing checks -> still Waiting.
    let woken_second = tasks
        .wake_on_check(&DurableTaskCheck {
            workspace_id: &case.held.acquired.opened.tenant_id,
            installation_id,
            repository_id,
            head: HEAD,
            delivery: "delivery-ci-unit-pass",
            check: Some(DeliveredCheck {
                id: 102,
                name: "ci-unit",
                app: "github-actions",
                status: "completed",
                conclusion: Some("success"),
            }),
        })
        .await
        .expect("deliver 2 of 3 passing checks");
    assert_eq!(woken_second, 0, "2 of 3 passing checks must not wake task");
    let (_, _, _, completed_2) = read_task_wait_state(case, &durable_task).await;
    assert_eq!(
        completed_2, 2,
        "wait_checks aggregated second completed check"
    );

    verify_out_of_tx_recheck(case, &server, &tasks, &durable_task).await;

    server.finish().await;
    fixture.model.finish().await.expect("model cleanup");

    Box::pin(verify_immediate_wake_on_failing_check(case, &three_pending)).await;
}

async fn verify_out_of_tx_recheck(
    case: &Case,
    server: &Server,
    tasks: &DurableTasks,
    durable_task: &Uuid7,
) {
    let all_passed = [
        ("ci-build", 101u64, "completed", Some("success")),
        ("ci-unit", 102u64, "completed", Some("success")),
        ("ci-lint", 103u64, "completed", Some("success")),
    ];
    push_pr_checks(server, &all_passed);

    let db_for_hook = case.held.fixtures.database.clone();
    let (max_checked_out, observed_http) =
        (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let (max_ref, calls_ref) = (Arc::clone(&max_checked_out), Arc::clone(&observed_http));
    server.observe_requests(move |_method, path| {
        let (db, calls, max) = (
            db_for_hook.clone(),
            Arc::clone(&calls_ref),
            Arc::clone(&max_ref),
        );
        async move {
            if !path.contains("/pulls/") && !path.contains("/check-runs") {
                return;
            }
            calls.fetch_add(1, Ordering::SeqCst);
            // Allow sqlx's async `after_release` hook on already-dropped connections to settle;
            // a connection held across this HTTP call stays checked out for the entire wait.
            let mut checked_out = 0;
            for _ in 0..50 {
                checked_out = db.snapshot().map_or(0, |s| s.open.saturating_sub(s.idle));
                if checked_out == 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            max.fetch_max(checked_out, Ordering::SeqCst);
        }
    });

    age_wait_recheck_timer(case, durable_task).await;
    let claimed = claim_batch(&case.held.fixtures.database)
        .await
        .expect("claim wait_recheck");
    let recheck_timer = claimed
        .iter()
        .find(|t| t.durable_task_id.as_ref() == Some(durable_task))
        .expect("claimed wait_recheck timer");

    let outcome = tasks
        .recheck_wait(recheck_timer)
        .await
        .expect("out-of-tx wait_recheck");
    assert_eq!(outcome, afd_cron::TimerOutcome::Fired);
    assert!(
        observed_http.load(Ordering::SeqCst) >= 2,
        "live GitHub HTTP reads"
    );
    assert_eq!(
        max_checked_out.load(Ordering::SeqCst),
        0,
        "CNX violated: database pool connection was held during GitHub HTTP request"
    );

    let (final_status, _, remaining_timers, _) = read_task_wait_state(case, durable_task).await;
    assert_eq!(
        final_status, "ready",
        "task woke once after all 3 checks settled"
    );
    assert_eq!(
        remaining_timers, 0,
        "wait_recheck timer cancelled once task woke"
    );
}

async fn age_wait_recheck_timer(case: &Case, durable_task: &Uuid7) {
    let db = &case.held.fixtures.database;
    let mut conn = db.acquire().await.expect("age timer conn");
    sqlx::query(
        "UPDATE loops.timers SET fire_at = $1 \
         WHERE durable_task_id = $2 AND timer_type = 'wait_recheck' \
           AND cancelled_at IS NULL AND fired_at IS NULL",
    )
    .bind(clock::before(clock::now(), Duration::from_secs(1)).to_sqlx())
    .bind(durable_task)
    .execute(&mut *conn)
    .await
    .expect("age wait_recheck timer");
}

async fn verify_immediate_wake_on_failing_check(
    case: &Case,
    three_pending: &[(&str, u64, &str, Option<&str>)],
) {
    let fail_case = case.sibling().await;
    let fail_fixture = Decisions::create(&fail_case).await;
    let fail_task = fail_fixture.bind_goal().await;
    let fail_server = Server::start(vec![]).await;
    let fail_tasks: DurableTasks = github_authority::tasks(&fail_fixture, &fail_server).await;
    let _target2 = publication_refusal::prepared(&fail_case, fail_task.clone()).await;
    let (cp2, _) = capture(&fail_fixture, &fail_task).await;
    let sem2 = decision(&fail_fixture, fail_task.clone(), &cp2).await;
    let fail_task_id = id(&sem2.durable_task.durable_task_id);
    push_pr_checks(&fail_server, three_pending);
    push_pr_checks(&fail_server, three_pending);
    assert_eq!(
        completed(&fail_case, &fail_tasks, sem2).await,
        DurableTaskState::Waiting
    );
    let (fail_repo_id, fail_install_id) = read_armed_ids(&fail_case, &fail_task_id).await;
    let woken_fail = fail_tasks
        .wake_on_check(&DurableTaskCheck {
            workspace_id: &fail_case.held.acquired.opened.tenant_id,
            installation_id: fail_install_id,
            repository_id: fail_repo_id,
            head: HEAD,
            delivery: "delivery-ci-build-fail",
            check: Some(DeliveredCheck {
                id: 101,
                name: "ci-build",
                app: "github-actions",
                status: "completed",
                conclusion: Some("failure"),
            }),
        })
        .await
        .expect("deliver failing check");
    assert_eq!(
        woken_fail, 1,
        "a failing check must wake the waiting task immediately even while siblings run"
    );
    let (fail_status, _, _, _) = read_task_wait_state(&fail_case, &fail_task_id).await;
    assert_eq!(fail_status, "ready");

    fail_server.finish().await;
    fail_fixture
        .model
        .finish()
        .await
        .expect("fail model cleanup");
    fail_case.held.fixtures.cleanup().await;
}
