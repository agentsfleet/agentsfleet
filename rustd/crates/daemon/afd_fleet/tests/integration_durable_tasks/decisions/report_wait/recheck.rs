//! A check that finishes after the report read the head, but before its wait
//! is armed, finds no waiting task to wake; the read after arming wakes it.

use af_wire::durable_task::DurableTaskState;

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        fixture::Decisions,
        github_authority, publication_refusal,
    },
    capture, completed,
    support::{Observation, counts, decision, observe},
};
use afd_fleet::test_util::github::Server;

// Value: protects=a WAIT whose checks finish while the report commits still
// wakes its task once; fails_when=the report stops reading the head after the
// arming commit, or that read wakes the task twice; why_new=the delivery that
// lands between the report's read and its commit found no waiting task, and
// the task waited forever; seam=the production report over live Postgres, the
// GitHub fixture answering pending checks, then finished ones.
#[tokio::test]
async fn a_check_that_finishes_while_the_wait_is_armed_still_wakes_the_task() {
    exercise(async |case| Box::pin(finished_while_arming(case, Observation::Success)).await).await;
}

// Value: protects=a check another app posts (Vercel, Greptile) that finishes
// while the wait is armed wakes the task as an Actions run does; fails_when=the
// post-arming read counts only Actions runs; seam=as above, the finished check
// posted by `vercel`.
#[tokio::test]
async fn a_check_finished_before_arming_wakes_the_task() {
    exercise(async |case| {
        Box::pin(finished_while_arming(case, Observation::ExternalSuccess)).await;
    })
    .await;
}

async fn finished_while_arming(case: &Case, finished: Observation) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let _target = publication_refusal::prepared(case, task.clone()).await;
    let (checkpoint, _saved) = capture(&fixture, &task).await;
    let semantic = decision(&fixture, task.clone(), &checkpoint).await;
    let durable_task_id = id(&semantic.durable_task.durable_task_id);
    // The report reads the checks running; they finish before the wait is armed.
    observe(&server, Observation::Pending);
    observe(&server, finished);
    assert_eq!(
        completed(case, &tasks, semantic).await,
        DurableTaskState::Ready
    );
    let (continuations, generation, live_waits, _, _) = counts(case, &durable_task_id).await;
    assert_eq!(
        (continuations, generation, live_waits),
        (1, 3, 0),
        "one continuation past the wait, and no wait left armed"
    );
    server.finish().await;
    fixture.model.finish().await.expect("model cleanup");
}

// Value: protects=a published task that settles Blocked on a head whose checks
// are already settled arms no wait and never triggers a self-wake loop in
// announce -> recheck; fails_when=settle arms a wait on an already-settled
// head; seam=production publication + Blocked report over live Postgres and GitHub fixture.
#[tokio::test]
async fn integration_a_blocked_publisher_with_settled_checks_arms_no_wait_and_does_not_recheck() {
    for conclusion in ["success", "failure"] {
        exercise(async |case| {
            Box::pin(assert_settled_blocked_arms_nothing(case, conclusion)).await;
        })
        .await;
    }
}

async fn assert_settled_blocked_arms_nothing(case: &Case, conclusion: &str) {
    use super::super::{publication_refusal::prepared, publication_transport::script};
    use af_wire::durable_task::{DurableTaskDisposition, DurableTaskReport};
    use afd_fleet::durable_task::DurableTaskLifecycle as _;

    const OLD: &str = "0000000000000000000000000000000000000000";
    const PUBLISHED: &str = "3333333333333333333333333333333333333333";

    let fixture = Decisions::create(case).await;
    let server = Server::start(vec![]).await;
    let version = fixture.bind_goal().await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = garde::Unvalidated::new(prepared(case, version.clone()).await)
        .validate()
        .expect("bounded publication");
    script(&server);
    tasks
        .publish_effect(case.run(), &input)
        .await
        .expect("native publication");
    push_settled_head(&server, OLD, PUBLISHED, conclusion);
    let task = id(&version.durable_task_id);
    let report = DurableTaskReport {
        durable_task: version,
        disposition: DurableTaskDisposition::Blocked,
        decision_call_id: None,
        checkpoint_id: None,
        covered_input_sequence: 0,
        effect_watermark: 1,
    };
    assert_eq!(
        completed(case, &tasks, report).await,
        DurableTaskState::Blocked
    );
    let (continuations, cont_gen, live_waits, _, _) = counts(case, &task).await;
    assert_eq!(
        (continuations, cont_gen, live_waits),
        (0, 0, 0),
        "conclusion={conclusion}: no continuation staged and no live wait armed"
    );
    server.finish().await;
    fixture.model.finish().await.expect("model cleanup");
}

fn push_settled_head(server: &Server, base: &str, head: &str, conclusion: &str) {
    let repository = serde_json::json!({"id":101,"full_name":"example/linkwarden"});
    server.push(serde_json::json!({
        "fixture_request":{"method":"GET","path":"/repos/example/linkwarden/pulls/101"},
        "response":{"number":101,"state":"open","merged":false,
            "head":{"sha":head,"ref":"repair","repo":repository},
            "base":{"sha":base,"ref":"main","repo":repository}}
    }));
    let runs = serde_json::json!([{"id":100,"name":"test","app":{"slug":"github-actions"},
        "head_sha":head,"status":"completed","conclusion":conclusion}]);
    server.push(serde_json::json!({
        "fixture_request":{"method":"GET",
            "path":format!("/repos/example/linkwarden/commits/{head}/check-runs?filter=latest&per_page=100")},
        "response":{"total_count":1,"check_runs":runs}
    }));
}
