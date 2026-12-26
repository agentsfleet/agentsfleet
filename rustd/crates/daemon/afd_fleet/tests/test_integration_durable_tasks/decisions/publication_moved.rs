//! A publication GitHub refused for a moved head is refused and moves the
//! task to the live head; any other failed mutation stays uncertain.

use af_core::error_code;
use af_wire::durable_task::{DurableTaskEffectInput, DurableTaskEffectState};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_fleet::test_util::github::{Server, script_head_moved};
use serde_json::{Value, json};

use super::{
    super::fixture::{Case, exercise, id},
    fixture::Decisions,
    github_authority,
    publication_refusal::prepared,
    publication_transport::preparation,
};

const LIVE_HEAD: &str = "9999999999999999999999999999999999999999";
const LIVE_TREE: &str = "8888888888888888888888888888888888888888";

fn valid(input: DurableTaskEffectInput) -> garde::Valid<DurableTaskEffectInput> {
    garde::Unvalidated::new(input)
        .validate()
        .expect("a bounded publication")
}

/// GitHub's answer when `expectedHeadOid` is not the branch's head.
fn head_moved() -> Value {
    json!({"data":{"createCommitOnBranch":null},"errors":[{"type":"STALE_DATA",
        "path":["createCommitOnBranch"],"locations":[{"line":1,"column":51}],
        "message":format!("Expected branch to point to \"{}\" but it did not. Pull and try again.", "0".repeat(40))}]})
}

// Value: protects=a mutation GitHub refused for a moved head is recorded refused, moves
// the task to the live head and leaves the next publication free, while a timeout or any
// other mutation error stays unknown; fails_when=the expected-head answer is recorded
// unknown, the task keeps its stale head, or a 504 or another GraphQL error is recorded
// refused; why_new=a lost race at the mutation left the task blocked on an uncertain
// effect forever; seam=the production publication verb over live Postgres and a scripted
// GitHub origin.
#[tokio::test]
async fn test_integration_publish_head_mismatch_refuses_and_timeout_stays_unknown() {
    exercise(moved).await;
    let timeout = json!({"fixture_http_status":504,"fixture_http_body":{"message":"timeout"}});
    exercise(async |case: &Case| uncertain(case, timeout).await).await;
    let other = json!({"data":{"createCommitOnBranch":null},"errors":[{"path":["createCommitOnBranch"],
        "message":"Something went wrong while executing your query."}]});
    exercise(async |case: &Case| uncertain(case, other).await).await;
}

async fn moved(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = prepared(case, task).await;
    let durable_task_id = id(&input.durable_task.durable_task_id);
    preparation(&server);
    server.push(
        json!({"fixture_request":{"method":"POST","path":"/graphql","publication":true},
        "response":head_moved()}),
    );
    script_head_moved(&server, LIVE_HEAD, LIVE_TREE);
    let (receipt, replayed) = tasks
        .publish_effect(case.run(), &valid(input.clone()))
        .await
        .expect("a refused head is answered with the refused effect");
    assert!(!replayed);
    assert_eq!(receipt.state, DurableTaskEffectState::Refused);
    assert_eq!(receipt.commit, None);
    let target: (String, String) =
        sqlx::query_as("SELECT target->>'head', target->>'tree' FROM fleet.tasks WHERE id=$1")
            .bind(&durable_task_id)
            .fetch_one(
                &mut *case
                    .held
                    .fixtures
                    .database
                    .acquire()
                    .await
                    .expect("observer"),
            )
            .await
            .expect("the task's target");
    assert_eq!(target, (LIVE_HEAD.to_owned(), LIVE_TREE.to_owned()));
    let mut next = input;
    next.operation_id = mint_id().into();
    let refusal = tasks
        .publish_effect(case.run(), &valid(next))
        .await
        .expect_err("a publication on the old head is stale");
    assert_eq!(
        refusal.code(),
        error_code::DURABLE_TASK_STALE_STATE,
        "a refused effect does not block the next publication as uncertain"
    );
    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

async fn uncertain(case: &Case, answer: Value) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = prepared(case, task).await;
    preparation(&server);
    server.push(
        json!({"fixture_request":{"method":"POST","path":"/graphql","publication":true},
        "response":answer}),
    );
    // The answer the uncertain effect is read back through: no commit yet.
    server.push(json!({"data":{"repository":{"databaseId":101,
        "ref":{"target":{"history":{"nodes":[]}}}}}}));
    let (receipt, _) = tasks
        .publish_effect(case.run(), &valid(input))
        .await
        .expect("a failed mutation is answered as uncertain");
    assert_eq!(receipt.state, DurableTaskEffectState::Unknown, "{answer}");
    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}
