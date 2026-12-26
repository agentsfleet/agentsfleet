//! Native allocation and remote preflight refusal, with no branch mutation.
use super::{
    super::fixture::{Case, exercise, id},
    fixture::Decisions,
    github_authority,
};
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskEffectInput, DurableTaskEffectState,
    DurableTaskFileChange,
};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTaskRefusal, DurableTasks};
use afd_fleet::test_util::github::Server;
use serde_json::json;

#[tokio::test]
async fn publication_allocates_once_and_closed_pr_refuses_before_any_ref_mutation() {
    exercise(refusal).await;
}

async fn refusal(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = prepared(case, task).await;
    stale_inputs(&tasks, case, &input).await;
    server.push(
        json!({"fixture_request":{"method":"GET","path":"/repos/example/linkwarden/pulls/101"},
        "response":{"number":101,"state":"closed","merged":false,
            "head":endpoint("repair"),"base":endpoint("main")}}),
    );
    assert_refusal(&tasks, case, input).await;
    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

async fn assert_refusal(tasks: &DurableTasks, case: &Case, input: DurableTaskEffectInput) {
    let valid = garde::Unvalidated::new(input.clone())
        .validate()
        .expect("valid publication");
    assert_eq!(
        tasks
            .publish_effect(case.run(), &valid)
            .await
            .expect_err("closed PR cannot publish")
            .code(),
        DurableTaskRefusal::InvalidTarget.code()
    );
    let (receipt, replayed) = tasks
        .publish_effect(case.run(), &valid)
        .await
        .expect("durable refused replay");
    assert!(replayed);
    assert_eq!(receipt.state, DurableTaskEffectState::Refused);
    assert!(receipt.commit.is_none());
    assert_eq!(receipt.ordinal, 1);
    conflict(tasks, case, input).await;
    let counts: (i64, i32) = sqlx::query_as("SELECT (SELECT count(*) FROM fleet.task_commits WHERE durable_task_id=t.id), used_commits FROM fleet.tasks t WHERE id=$1")
        .bind(id(&valid.durable_task.durable_task_id)).fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("observer")).await.expect("publication counters");
    assert_eq!(counts, (1, 0));
}

async fn conflict(tasks: &DurableTasks, case: &Case, mut input: DurableTaskEffectInput) {
    input.tested_tree = "3".repeat(40);
    let valid = garde::Unvalidated::new(input)
        .validate()
        .expect("different valid request");
    assert_eq!(
        tasks
            .publish_effect(case.run(), &valid)
            .await
            .expect_err("changed request cannot replay the operation")
            .code(),
        DurableTaskRefusal::ReplayConflict.code()
    );
}

async fn stale_inputs(tasks: &DurableTasks, case: &Case, input: &DurableTaskEffectInput) {
    for mismatch in ["source", "head", "cursor", "generation"] {
        let mut changed = input.clone();
        match mismatch {
            "source" => changed.source_item_id = mint_id().into(),
            "head" => changed.expected_head = "f".repeat(40),
            "cursor" => changed.covered_input_sequence += 1,
            _ => changed.durable_task.generation += 1,
        }
        let valid = garde::Unvalidated::new(changed)
            .validate()
            .expect("well-shaped stale request");
        assert_eq!(
            tasks
                .publish_effect(case.run(), &valid)
                .await
                .expect_err("stale source, head, cursor or generation cannot allocate")
                .code(),
            DurableTaskRefusal::StaleState.code()
        );
    }
}

pub(super) async fn prepared(
    case: &Case,
    task: DecisionDurableTaskVersion,
) -> DurableTaskEffectInput {
    let mut connection = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("accepted publication fixture");
    let durable_task_id = id(&task.durable_task_id);
    let (source, sequence): (Uuid7, i64) = sqlx::query_as(
        "SELECT originating_task_item_id,input_sequence FROM fleet.tasks WHERE id=$1",
    )
    .bind(&durable_task_id)
    .fetch_one(&mut *connection)
    .await
    .expect("actual accepted source");
    DurableTaskEffectInput {
        operation_id: mint_id().into(),
        fencing_token: case.run().fencing_token,
        durable_task: task,
        source_item_id: source.into(),
        covered_input_sequence: u64::try_from(sequence).expect("input sequence"),
        expected_head: "0".repeat(40),
        tested_tree: "2".repeat(40),
        changes: vec![DurableTaskFileChange {
            path: "README.md".to_owned(),
            contents: Some("Zml4".to_owned()),
        }],
    }
}

/// Why the refusal `capture` heard was recorded, as an operator reads it.
pub(super) fn recorded_reason(capture: &Capture) -> Option<String> {
    let mut events = capture.events().into_iter();
    let refused = events.find(|event| event.field("event") == Some("dt_effect_refused"))?;
    refused.field("reason").map(str::to_owned)
}

pub(super) fn endpoint(branch: &str) -> serde_json::Value {
    json!({"ref":branch,"sha":"0".repeat(40),"repo":{"id":101,"full_name":"example/linkwarden","default_branch":"main"}})
}

// Value: protects=a change whose tree GitHub makes differently is told as that,
// and nothing is published; fails_when=the fleet reads that its target is
// unavailable, or the branch is written; why_new=the mismatch answered an error
// whose code alone reaches the fleet; seam=the production publication verb over
// live Postgres and a scripted GitHub origin; no_claim=why GitHub's tree differs.
#[tokio::test]
async fn integration_a_change_github_makes_differently_says_so_and_publishes_nothing() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = fixture.bind_goal().await;
        let server = Server::start(vec![]).await;
        let tasks = github_authority::publisher(&fixture, &server).await;
        let mut input = prepared(case, task).await;
        input.tested_tree = "4".repeat(40);
        let input = garde::Unvalidated::new(input)
            .validate()
            .expect("bounded publication");
        // GitHub answers the tree `2…`, and no write of the branch is scripted.
        super::publication_transport::preparation(&server);

        let capture = Capture::install();
        let (receipt, _replayed) = tasks
            .publish_effect(case.run(), &input)
            .await
            .expect("a refused receipt");

        assert_eq!(recorded_reason(&capture).as_deref(), Some("tree_differs"));
        assert_eq!(receipt.state, DurableTaskEffectState::Refused);
        assert_eq!(
            receipt.refusal.as_deref(),
            Some(
                "The files GitHub would hold after this change are not the files that were \
                 tested. Nothing was published."
            )
        );
        server.finish().await;
        fixture.model.finish().await.expect("fixture cleanup");
    })
    .await;
}
