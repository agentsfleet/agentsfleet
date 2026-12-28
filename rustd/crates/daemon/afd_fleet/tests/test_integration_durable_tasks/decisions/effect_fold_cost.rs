//! Statement cost proofs for folded effect allocation, moved-head refusal,
//! and confirmation replay without post-commit task reads.

use std::time::Duration;

use af_core::error_code;
use af_wire::durable_task::{DurableTaskEffectInput, DurableTaskEffectState};
use afd_bus::{Received, Subject};
use afd_db::test_util::{
    mint_id,
    statements::{Window, counted_database},
};
use afd_fleet::{
    durable_task::{DurableTaskLifecycle as _, DurableTasks},
    test_util::github::{Server, script_head_moved},
};
use serde_json::{Value, json};

use super::{
    super::fixture::{Case, id},
    fixture::Decisions,
    github_authority,
    publication_refusal::prepared,
    publication_transport::{preparation, script},
};

const LIVE_HEAD: &str = "9999999999999999999999999999999999999999";
const LIVE_TREE: &str = "8888888888888888888888888888888888888888";

pub(super) fn valid(input: DurableTaskEffectInput) -> garde::Valid<DurableTaskEffectInput> {
    garde::Unvalidated::new(input)
        .validate()
        .expect("bounded effect input")
}

fn head_moved_response() -> Value {
    json!({"data":{"createCommitOnBranch":null},"errors":[{"type":"STALE_DATA",
        "path":["createCommitOnBranch"],"locations":[{"line":1,"column":51}],
        "message":format!("Expected branch to point to \"{}\" but it did not. Pull and try again.", "0".repeat(40))}]})
}

pub(super) async fn subscribe_tail(case: &Case) -> afd_bus::Subscription {
    case.held
        .fixtures
        .bus()
        .subscribe(&Subject::ThreadItems(case.scope.fleet_id.clone()))
        .await
        .expect("tail subscribes")
}

pub(super) async fn next_task_changed(tail: &mut afd_bus::Subscription) -> Option<(String, u64)> {
    tokio::time::timeout(Duration::from_millis(750), async {
        loop {
            if let Ok(Received::Message(msg)) = tail.recv().await {
                let frame: Value = serde_json::from_str(&msg.payload).expect("tail json");
                if frame.get("kind").and_then(Value::as_str) == Some("durable_task_changed") {
                    let task_id = frame
                        .get("durable_task_id")
                        .and_then(Value::as_str)
                        .expect("id")
                        .to_owned();
                    let version = frame
                        .get("resource_version")
                        .and_then(Value::as_u64)
                        .expect("version");
                    return (task_id, version);
                }
            }
        }
    })
    .await
    .ok()
}

async fn assert_fast_reject_costs(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    input: &DurableTaskEffectInput,
) {
    let pool = &case.held.fixtures.database;
    for kind in ["head", "cursor", "source"] {
        let mut stale = input.clone();
        match kind {
            "head" => stale.expected_head = "f".repeat(40),
            "cursor" => stale.covered_input_sequence += 1,
            _ => stale.source_item_id = mint_id().into(),
        }
        let acq_before = pool.acquires();
        let window = Window::open(owner).await;
        let err = tasks
            .publish_effect(case.run(), &valid(stale))
            .await
            .expect_err("stale input refused");
        let ran = window.close().await;
        assert_eq!(err.code(), error_code::DURABLE_TASK_STALE_STATE, "{kind}");
        assert_eq!(pool.acquires() - acq_before, 1, "{kind}");
        if kind == "source" {
            assert_eq!(ran.calls_containing("fleet.task_items"), 1);
            assert_eq!(ran.calls_containing("FOR SHARE OF c"), 0);
            assert_eq!(ran.total(), 5, "{:?}", ran.statements());
        } else {
            assert_eq!(ran.calls_containing("fleet.task_items"), 0, "{kind}");
            assert_eq!(ran.total(), 4, "{kind}: {:?}", ran.statements());
        }
    }
}

async fn assert_refuse_moved_cost(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    server: &Server,
    input: &DurableTaskEffectInput,
) {
    let mut tail = subscribe_tail(case).await;
    let pool = &case.held.fixtures.database;
    preparation(server);
    server.push(
        json!({"fixture_request":{"method":"POST","path":"/graphql","publication":true},
        "response":head_moved_response()}),
    );
    script_head_moved(server, LIVE_HEAD, LIVE_TREE);

    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let (receipt, replayed) = tasks
        .publish_effect(case.run(), &valid(input.clone()))
        .await
        .expect("moved head returns refused receipt");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;

    assert!(!replayed);
    assert_eq!(receipt.state, DurableTaskEffectState::Refused);
    let task_id = id(&input.durable_task.durable_task_id);
    let stored = tasks.read(&case.scope, &task_id).await.expect("task read");
    assert_eq!(
        next_task_changed(&mut tail).await,
        Some((task_id.to_string(), stored.resource_version))
    );
    assert_eq!(ran.calls_containing("RETURNING t.resource_version"), 1);
    assert_eq!(ran.calls_containing("LEFT JOIN LATERAL"), 2);
    assert_eq!(acquires, 6, "{:?}", ran.statements());
    assert_eq!(ran.total(), 20, "{:?}", ran.statements());
}

async fn assert_confirm_replay(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    server: &Server,
    input: DurableTaskEffectInput,
) {
    let task_id = id(&input.durable_task.durable_task_id);
    script(server);
    let (db, tid) = (case.held.fixtures.database.clone(), task_id.clone());
    server.observe_requests(move |method, path| {
        let (db, tid) = (db.clone(), tid.clone());
        async move {
            if method == "POST" && path == "/graphql" {
                sqlx::query("UPDATE fleet.task_commits SET status = 'confirmed', commit_oid = $2, updated_at = now() WHERE durable_task_id = $1")
                    .bind(&tid)
                    .bind("3".repeat(40))
                    .execute(&mut *db.acquire().await.expect("db"))
                    .await
                    .expect("pre-confirm");
            }
        }
    });
    let expected = tasks
        .read(&case.scope, &task_id)
        .await
        .expect("before")
        .resource_version
        + 2;
    let mut tail = subscribe_tail(case).await;
    let pool = &case.held.fixtures.database;
    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let (receipt, replayed) = tasks
        .publish_effect(case.run(), &valid(input))
        .await
        .expect("replay confirm");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before - 1;

    assert!(!replayed);
    assert_eq!(receipt.state, DurableTaskEffectState::Confirmed);
    assert_eq!(
        tasks
            .read(&case.scope, &task_id)
            .await
            .expect("after")
            .resource_version,
        expected
    );
    assert_eq!(
        next_task_changed(&mut tail).await,
        Some((task_id.to_string(), expected))
    );
    assert_eq!(ran.calls_containing("LEFT JOIN LATERAL"), 2);
    assert_eq!(acquires, 6, "{:?}", ran.statements());
    assert_eq!(ran.total() - 1, 20, "{:?}", ran.statements());
}

async fn with_counted_publisher<F, Fut>(run_case: F)
where
    F: FnOnce(Case, afd_db::Db, DurableTasks, Server, DurableTaskEffectInput) -> Fut,
    Fut: Future<Output = (Case, afd_db::Db, Server)>,
{
    let (lane, owner) = counted_database().await;
    let case = Case::create(&lane).await;
    let fixture = Decisions::create(&case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = prepared(&case, task).await;
    let model = fixture.model;
    let (case, owner, server) = Box::pin(run_case(case, owner, tasks, server, input)).await;
    server.finish().await;
    model.finish().await.expect("fixture cleanup");
    owner.close().await;
    case.held.fixtures.cleanup().await;
    lane.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_allocate_fast_reject_and_refuse_moved_cost() {
    Box::pin(with_counted_publisher(
        async |case, owner, tasks, server, input| {
            assert_fast_reject_costs(&case, &owner, &tasks, &input).await;
            assert_refuse_moved_cost(&case, &owner, &tasks, &server, &input).await;
            (case, owner, server)
        },
    ))
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_confirm_replay_publishes_locked_version_without_read() {
    Box::pin(with_counted_publisher(
        async |case, owner, tasks, server, input| {
            assert_confirm_replay(&case, &owner, &tasks, &server, input).await;
            (case, owner, server)
        },
    ))
    .await;
}
