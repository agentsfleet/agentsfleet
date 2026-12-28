//! Statement, acquire, and vault-decrypt cost of durable-task GitHub sessions
//! and authority holds.

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskEffectState;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::{Window, counted_database};
use afd_fleet::durable_task::{
    DurableTaskLifecycle as _, DurableTaskRefusal, DurableTaskReportOwner as _, DurableTasks,
    HeadRefresh,
};
use afd_fleet::test_util::github::{Server, script_head_check};
use serde_json::json;

use super::{
    super::fixture::{Case, id},
    effect_readback::seed,
    fixture::Decisions,
    github_authority,
    publication_refusal::prepared,
    publication_transport,
};

pub(super) async fn mark_ready(case: &Case, task_id: &Uuid7) {
    sqlx::query("UPDATE fleet.tasks SET status = 'ready' WHERE id = $1")
        .bind(task_id)
        .execute(&mut *case.held.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("mark task ready");
}

pub(super) async fn insert_github_connection(pool: &afd_db::Db, tenant: &Uuid7, account: &str) {
    sqlx::query(
        "INSERT INTO app.connections \
         (id, provider, external_account_id, tenant_id, created_at, updated_at) \
         VALUES ($1, 'github', $2, $3, now(), now())",
    )
    .bind(mint_id())
    .bind(account)
    .bind(tenant)
    .execute(&mut *pool.acquire().await.expect("db"))
    .await
    .expect("insert github connection");
}

async fn clear_restriction(pool: &afd_db::Db, restriction: &Uuid7) {
    sqlx::query("DELETE FROM fleet.access_restrictions WHERE id = $1")
        .bind(restriction)
        .execute(&mut *pool.acquire().await.expect("db"))
        .await
        .expect("clear restriction");
}

async fn assert_session_with_cost(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    server: &Server,
    effect: &Uuid7,
) {
    server.push(json!({
        "data": {"repository": {"databaseId": 101, "ref": {"target": {"history": {"nodes": []}}}}}
    }));
    let pool = &case.held.fixtures.database;
    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let receipt = tasks
        .effect(case.run(), effect)
        .await
        .expect("unknown effect reconciles through read_session");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;

    assert_eq!(receipt.state, DurableTaskEffectState::Unknown);
    // effects::read::load = 2 SQL / 1 acquire;
    // Github::session_with = 2 SQL / 2 acquires / 1 vault decrypt (was 8 / 6 / 2).
    assert_eq!(acquires, 3, "{:?}", ran.statements());
    assert_eq!(ran.total(), 4, "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("vault.tenant_secrets"), 1);
    assert_eq!(ran.calls_containing("AS vault_restrictions"), 1);
    assert_eq!(ran.calls_containing("SELECT EXISTS"), 0);
}

async fn assert_read_session_for_scope_cost(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    server: &Server,
    task_id: &Uuid7,
) {
    mark_ready(case, task_id).await;
    script_head_check(server, &"0".repeat(40));
    let pool = &case.held.fixtures.database;
    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let outcome = tasks
        .refresh_head(case.scope.clone(), task_id.clone())
        .await
        .expect("unchanged head refreshes cleanly");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;

    assert_eq!(outcome, HeadRefresh::Proceed);
    // ready_pr_target = 1 SQL / 1 acquire;
    // Github::read_session_for_scope = 2 SQL / 2 acquires / 1 vault decrypt (was 7 / 6 / 2).
    assert_eq!(acquires, 3, "{:?}", ran.statements());
    assert_eq!(ran.total(), 3, "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("vault.tenant_secrets"), 1);
    assert_eq!(ran.calls_containing("FROM identity.workspaces w"), 1);
    assert_eq!(ran.calls_containing("SELECT EXISTS"), 0);
}

async fn assert_restricted_scope_refuses_before_vault(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    task_id: &Uuid7,
) {
    let restriction = case
        .held
        .fixtures
        .restrict_vault(&case.held.fleet, "github")
        .await;
    let pool = &case.held.fixtures.database;
    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let outcome = tasks
        .refresh_head(case.scope.clone(), task_id.clone())
        .await
        .expect("restricted head refresh proceeds without touching vault");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;

    assert_eq!(outcome, HeadRefresh::Proceed);
    // ready_pr_target (1 SQL) + select_scope_github_mint (1 SQL); zero vault reads.
    assert_eq!(acquires, 2, "{:?}", ran.statements());
    assert_eq!(ran.total(), 2, "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("vault.tenant_secrets"), 0);
    clear_restriction(pool, &restriction).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_github_session_with_and_read_session_for_scope_cost() {
    let (lane, owner) = counted_database().await;
    let case = Case::create(&lane).await;
    let fixture = Decisions::create(&case).await;
    let task = fixture.bind_goal().await;
    let task_id = id(&task.durable_task_id);
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let effect = seed(&case, &task_id, 1, "unknown").await;

    assert_session_with_cost(&case, &owner, &tasks, &server, &effect).await;
    assert_read_session_for_scope_cost(&case, &owner, &tasks, &server, &task_id).await;
    assert_restricted_scope_refuses_before_vault(&case, &owner, &tasks, &task_id).await;

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
    owner.close().await;
    case.held.fixtures.cleanup().await;
    lane.cleanup().await;
}

async fn assert_hold_authority_refusal(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    task: &af_wire::durable_task::DecisionDurableTaskVersion,
    label: &str,
) {
    let input = garde::Unvalidated::new(prepared(case, task.clone()).await)
        .validate()
        .expect("bounded input");
    let window = Window::open(owner).await;
    let fault = tasks
        .publish_effect(case.run(), &input)
        .await
        .expect_err(label);
    let ran = window.close().await;
    assert_eq!(
        fault.code(),
        DurableTaskRefusal::InvalidTarget.code(),
        "{label}"
    );
    assert_eq!(
        ran.calls_containing("FOR SHARE OF c"),
        1,
        "{label}: {:?}",
        ran.statements()
    );
    assert_eq!(ran.calls_containing("vault.tenant_secrets"), 0, "{label}");
    assert_eq!(
        ran.calls_containing("FROM identity.workspaces WHERE id = $1"),
        0,
        "{label}"
    );
}

async fn assert_hold_authority_happy_path(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    server: &Server,
    task: &af_wire::durable_task::DecisionDurableTaskVersion,
) {
    publication_transport::script(server);
    let input = garde::Unvalidated::new(prepared(case, task.clone()).await)
        .validate()
        .expect("bounded input");
    let pool = &case.held.fixtures.database;
    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let (receipt, replayed) = tasks
        .publish_effect(case.run(), &input)
        .await
        .expect("restored authority publishes cleanly");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;
    assert!(!replayed);
    assert_eq!(receipt.state, DurableTaskEffectState::Confirmed);
    // reserve & issue each call hold_authority once (2 * 1 SQL = 2, was 2 * 3 = 6).
    assert_eq!(
        ran.calls_containing("FOR SHARE OF c"),
        2,
        "{:?}",
        ran.statements()
    );
    assert_eq!(ran.calls_containing("vault.tenant_secrets"), 1);
    assert_eq!(acquires, 7, "{:?}", ran.statements());
    assert_eq!(ran.total(), 25, "{:?}", ran.statements());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_github_hold_authority_cost_and_refusals() {
    let (lane, owner) = counted_database().await;
    let case = Case::create(&lane).await;
    let fixture = Decisions::create(&case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let pool = &case.held.fixtures.database;
    let tenant = &case.held.acquired.opened.tenant_id;

    // 1. Restricted fleet -> folded hold_github_authority.sql (1 SQL, FOR SHARE OF c) refuses InvalidTarget.
    let restriction = case
        .held
        .fixtures
        .restrict_vault(&case.held.fleet, "github")
        .await;
    assert_hold_authority_refusal(&case, &owner, &tasks, &task, "restricted fleet").await;
    clear_restriction(pool, &restriction).await;

    // 2. Missing app.connections row -> folded hold_github_authority.sql (1 SQL, FOR SHARE OF c) refuses InvalidTarget.
    let account: String = sqlx::query_scalar(
        "DELETE FROM app.connections WHERE tenant_id = $1 AND provider = 'github' RETURNING external_account_id",
    )
    .bind(tenant)
    .fetch_one(&mut *pool.acquire().await.expect("db"))
    .await
    .expect("drop github connection");
    assert_hold_authority_refusal(&case, &owner, &tasks, &task, "missing connection").await;

    // 3. Restored connection -> both reserve and issue run 1-SQL hold_authority (`FOR SHARE OF c`).
    insert_github_connection(pool, tenant, &account).await;
    assert_hold_authority_happy_path(&case, &owner, &tasks, &server, &task).await;

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
    owner.close().await;
    case.held.fixtures.cleanup().await;
    lane.cleanup().await;
}
