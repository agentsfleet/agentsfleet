//! A publication GitHub refused is refused, and one refused for a moved head
//! moves the task to the live head; a mutation with no sure answer stays
//! uncertain.

use af_core::error_code;
use af_core::test_util::trace::Capture;
use af_wire::durable_task::{
    DurableTaskEffectInput, DurableTaskEffectState, DurableTaskFileChange,
};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_fleet::test_util::github::{Server, script_head_moved, script_publish};
use serde_json::{Value, json};

use super::{
    super::fixture::{Case, exercise, id},
    fixture::Decisions,
    github_authority,
    publication_refusal::{prepared, recorded_reason},
    publication_transport::{preparation, script},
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
    exercise(async |case: &Case| Box::pin(uncertain(case, timeout)).await).await;
    let other = json!({"data":{"createCommitOnBranch":null},"errors":[{"path":["createCommitOnBranch"],
        "message":"Something went wrong while executing your query."}]});
    exercise(async |case: &Case| Box::pin(uncertain(case, other)).await).await;
}

const WORKFLOW: &str = ".github/workflows/check.yml";
/// What a workflow file reads without the Workflows permission.
const WITHHELD: &str = "This change edits a workflow file, and the agentsfleet GitHub App does not have the Workflows permission for this account. An owner can allow it in GitHub: Settings, then GitHub Apps, then agentsfleet, then Configure. Nothing was published.";
/// What a change GitHub itself refuses reads.
const FORBIDDEN: &str =
    "GitHub refused this change: Resource not accessible by integration. Nothing was published.";

// Value: protects=a change GitHub will not take, or this installation may not
// make, is refused with its reason, and the task publishes its next one;
// fails_when=the refusal is recorded unknown, which holds back every later
// publication, or a workflow file is sent although the permission is missing;
// seam=the production publication verb over live Postgres, a real token
// exchange and a scripted GitHub origin.
#[tokio::test]
async fn integration_a_refused_change_says_why_and_leaves_the_next_one_free() {
    exercise(refused).await;
}

#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn refused(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    server.withhold("workflows");
    let ordinary = prepared(case, task).await;
    let mut workflow = ordinary.clone();
    edits_workflow(&mut workflow);
    let mut forbidden = ordinary.clone();
    forbidden.operation_id = mint_id().into();
    // Only the ordinary changes reach GitHub, whose first answer is no.
    preparation(&server);
    server.push(
        json!({"fixture_request":{"method":"POST","path":"/graphql","publication":true},
        "response":{"data":{"createCommitOnBranch":null},"errors":[{"type":"FORBIDDEN",
            "path":["createCommitOnBranch"],"message":"Resource not accessible by integration"}]}}),
    );
    script(&server);
    let withheld = ("permission_withheld", WITHHELD);
    for (input, state, refusal) in [
        (workflow, DurableTaskEffectState::Refused, Some(withheld)),
        (
            forbidden,
            DurableTaskEffectState::Refused,
            Some(("github_refused", FORBIDDEN)),
        ),
        (ordinary, DurableTaskEffectState::Confirmed, None),
    ] {
        let capture = Capture::install();
        let (receipt, replayed) = tasks
            .publish_effect(case.run(), &valid(input))
            .await
            .expect("a refusal is answered with its receipt");
        assert!(!replayed);
        let reason = recorded_reason(&capture);
        assert_eq!(receipt.state, state);
        assert_eq!(reason.as_deref().zip(receipt.refusal.as_deref()), refusal);
    }
    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

/// Makes `input` another publication, of one workflow file.
fn edits_workflow(input: &mut DurableTaskEffectInput) {
    input.operation_id = mint_id().into();
    input.changes = vec![DurableTaskFileChange {
        path: WORKFLOW.to_owned(),
        contents: Some("Zml4".to_owned()),
    }];
}

// Value: protects=an owner who allows workflow files is believed at the task's
// next try; fails_when=the token made before the permission is used again, so
// the task repeats that it is missing until the token expires; seam=the
// production publication verb over live Postgres, a real token exchange and a
// scripted GitHub origin.
#[tokio::test]
async fn integration_a_permission_given_after_a_refusal_counts_at_once() {
    exercise(granted).await;
}

async fn granted(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    server.withhold("workflows");
    let mut first = prepared(case, task).await;
    edits_workflow(&mut first);
    let mut second = first.clone();
    edits_workflow(&mut second);
    let (receipt, _new) = tasks
        .publish_effect(case.run(), &valid(first))
        .await
        .expect("a refusal is answered with its receipt");
    assert_eq!(receipt.refusal.as_deref(), Some(WITHHELD));

    server.grant("workflows");
    let [head, tree, new_tree, commit] = ["0", "1", "2", "3"].map(|digit| digit.repeat(40));
    script_publish(&server, &head, &tree, "fix", WORKFLOW, &new_tree, &commit);
    let (receipt, _new) = tasks
        .publish_effect(case.run(), &valid(second))
        .await
        .expect("the change is published");
    assert_eq!(receipt.state, DurableTaskEffectState::Confirmed);
    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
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
