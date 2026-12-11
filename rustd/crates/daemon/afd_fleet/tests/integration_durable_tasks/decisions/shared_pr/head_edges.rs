//! Edge coverage for live pull-request head refresh (`head.rs`).

use std::time::Duration;

use af_core::id::Uuid7;
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{DurableTaskReportOwner as _, HeadRefresh};
use afd_fleet::policy::approved::Approved;
use sqlx::Connection as _;

use super::{
    super::super::fixture::{Case, exercise},
    super::{fixture::Decisions, github_authority},
    fixture::{H1, T1, bind_shared_pr_tasks},
};
use afd_fleet::test_util::github::{Server, script_head_moved};

#[tokio::test]
async fn integration_head_refresh_edges() {
    exercise(head_refresh_edges).await;
}

pub(super) async fn wait_for_blocked_waiter(db: &afd_db::Db, blocker_pid: i32) {
    let mut blocked = false;
    for _ in 0..150 {
        blocked = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)))",
        )
        .bind(blocker_pid)
        .fetch_one(&mut *db.acquire().await.expect("observer conn"))
        .await
        .expect("check pg_blocking_pids");
        if blocked {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        blocked,
        "expected concurrent transaction to wait on row lock"
    );
}

async fn head_refresh_edges(case: &Case) {
    let fixture = Decisions::create(case).await;
    let [task_id] = bind_shared_pr_tasks(&fixture, &["head-edge"])
        .await
        .try_into()
        .expect("one PR task");
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let approved = Approved::read_on(
        &mut case.held.fixtures.database.acquire().await.expect("db"),
        &case.held.fleet,
    )
    .await
    .expect("approved policy");

    assert_head_refresh_guards(case, &tasks, &task_id, &approved).await;
    assert_head_refresh_race_and_outage(case, &fixture, &tasks, &task_id, &approved, server).await;
    fixture.model.finish().await.expect("cleanup");
}

async fn assert_head_refresh_guards(
    case: &Case,
    tasks: &afd_fleet::durable_task::DurableTasks,
    task_id: &Uuid7,
    approved: &Approved,
) {
    assert_eq!(
        case.tasks
            .refresh_head(case.scope.clone(), task_id.clone(), approved)
            .await
            .expect("no github proceeds"),
        HeadRefresh::Proceed
    );
    assert_eq!(
        tasks
            .refresh_head(case.scope.clone(), mint_id(), approved)
            .await
            .expect("missing task proceeds"),
        HeadRefresh::Proceed
    );
    assert_eq!(
        tasks
            .refresh_head(case.scope.clone(), task_id.clone(), &Approved::none())
            .await
            .expect("unmatched binding proceeds"),
        HeadRefresh::Proceed
    );
}

async fn assert_head_refresh_race_and_outage(
    case: &Case,
    fixture: &Decisions<'_>,
    tasks: &afd_fleet::durable_task::DurableTasks,
    task_id: &Uuid7,
    approved: &Approved,
    server: Server,
) {
    script_head_moved(&server, H1, T1);
    let mut holder = case.held.fixtures.database.acquire().await.expect("holder");
    let mut tx = holder.begin().await.expect("tx");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .expect("pid");
    let _: Uuid7 =
        sqlx::query_scalar("SELECT id FROM fleet.durable_tasks WHERE id = $1 FOR UPDATE")
            .bind(task_id)
            .fetch_one(&mut *tx)
            .await
            .expect("lock task");
    let refresh_fut = tasks.refresh_head(case.scope.clone(), task_id.clone(), approved);
    let pause_fut = async {
        wait_for_blocked_waiter(&case.held.fixtures.database, pid).await;
        sqlx::query("UPDATE fleet.durable_tasks SET status = 'paused' WHERE id = $1")
            .bind(task_id)
            .execute(&mut *tx)
            .await
            .expect("pause task");
        tx.commit().await.expect("commit pause");
    };
    let (res, ()) = tokio::join!(refresh_fut, pause_fut);
    assert_eq!(res.expect("refresh proceeds"), HeadRefresh::Proceed);

    sqlx::query("UPDATE fleet.durable_tasks SET status = 'ready' WHERE id = $1")
        .bind(task_id)
        .execute(&mut *case.held.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("ready");
    server.push(serde_json::json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/pulls/101"},
        "response": {
            "number": 101, "state": "closed", "merged": false,
            "head": {"ref": "repair", "sha": H1, "repo": {"id": 101, "full_name": "example/linkwarden", "default_branch": "main"}},
            "base": {"ref": "main", "sha": H1, "repo": {"id": 101, "full_name": "example/linkwarden", "default_branch": "main"}}
        }
    }));
    assert_eq!(
        tasks
            .refresh_head(case.scope.clone(), task_id.clone(), approved)
            .await
            .expect("closed PR proceeds"),
        HeadRefresh::Proceed
    );
    // Fresh broker with an empty cache + stopped server -> read_session_for_scope fails -> Unavailable.
    server.finish().await;
    assert_cold_session_outage(case, fixture, task_id, approved).await;
}

async fn assert_cold_session_outage(
    case: &Case,
    fixture: &Decisions<'_>,
    task_id: &Uuid7,
    approved: &Approved,
) {
    let dead = Server::start(vec![]).await;
    let dead_client = dead.client.clone();
    dead.finish().await;
    let mut plane = case.held.fixtures.plane();
    let platform = afd_credential::credential::platform::Platform::load(
        &fixture.vault,
        &case.scope.workspace_id,
    )
    .await;
    plane.broker = std::sync::Arc::new(afd_credential::credential::Broker::new(
        std::sync::Arc::new(afd_credential::secrets::connector::Registry::default()),
        std::sync::Arc::new(afd_credential::credential::Vendors::new(
            platform,
            dead_client.clone(),
        )),
    ));
    let mut deps = fixture.dependencies.clone();
    deps.github = Some(afd_fleet::durable_task::Github::new(plane, dead_client));
    let cold_tasks = afd_fleet::durable_task::DurableTasks::new(
        case.held.runs.clone(),
        case.turns.clone(),
        deps,
    );
    assert_eq!(
        cold_tasks
            .refresh_head(case.scope.clone(), task_id.clone(), approved)
            .await
            .expect("unreachable session returns Unavailable"),
        HeadRefresh::Unavailable
    );
}
