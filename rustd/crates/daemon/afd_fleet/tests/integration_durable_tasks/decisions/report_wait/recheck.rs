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
