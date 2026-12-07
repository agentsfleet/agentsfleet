//! A report that cannot read a pull request's checks says so, and never settles
//! as though it had: its WAIT blocks, and its armed wait stays armed.

use af_core::test_util::trace::Capture;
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

/// How many records of `event` the capture holds.
fn said(capture: &Capture, event: &str) -> usize {
    capture
        .events()
        .iter()
        .filter(|seen| seen.field("event") == Some(event))
        .count()
}

// Value: protects=a WAIT whose workspace no longer holds the handle of
// its GitHub installation reads nothing, blocks as unverified and says whose
// authority was refused; fails_when=a missing handle still reads the pull
// request's checks, or the refusal settles the task as done; why_new=the
// refused read authority had no case; seam=the production report over live
// Postgres, the handle removed by the lane owner after the task was bound.
#[tokio::test]
async fn a_wait_whose_workspace_lost_its_installation_handle_blocks_and_says_so() {
    exercise(async |case| Box::pin(revoked(case)).await).await;
}

#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn revoked(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let _target = publication_refusal::prepared(case, task.clone()).await;
    let (checkpoint, _saved) = capture(&fixture, &task).await;
    let semantic = decision(&fixture, task.clone(), &checkpoint).await;
    let owner = case
        .held
        .fixtures
        .shared_lane()
        .open(afd_db::config::DbRole::Migrator, &[])
        .await;
    let removed =
        sqlx::query("DELETE FROM vault.secrets WHERE workspace_id = $1 AND key_name = 'github'")
            .bind(&case.scope.workspace_id)
            .execute(&mut *owner.acquire().await.expect("the owner's connection"))
            .await
            .expect("the installation handle is removed");
    owner.close().await;
    assert_eq!(removed.rows_affected(), 1, "the workspace held its handle");
    let capture = Capture::install();

    assert_eq!(
        completed(case, &tasks, semantic).await,
        DurableTaskState::Blocked
    );

    let seen: Vec<_> = capture
        .events()
        .iter()
        .filter_map(|event| event.field("event").map(str::to_owned))
        .collect();
    assert_eq!(
        said(&capture, "dt_report_read_authority_refused"),
        1,
        "{seen:?}"
    );
    drop(capture);
    // The refusal came before the App exchange the fixture scripted.
    drop(server);
    fixture.model.finish().await.expect("model cleanup");
}

// Value: protects=a wait armed by a report whose second read of the checks
// fails stays armed, and the failure is said once, so the next delivery for the
// head still wakes the task; fails_when=a failed second read cancels the wait,
// wakes the task, or is swallowed without a record; why_new=the failed recheck
// arm of an armed wait had no case; seam=the production report over live
// Postgres, the GitHub fixture answering the first read and then failing.
#[tokio::test]
async fn a_second_read_that_fails_leaves_the_armed_wait_armed() {
    exercise(async |case| Box::pin(unreadable_recheck(case)).await).await;
}

#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn unreadable_recheck(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let _target = publication_refusal::prepared(case, task.clone()).await;
    let (checkpoint, _saved) = capture(&fixture, &task).await;
    let semantic = decision(&fixture, task.clone(), &checkpoint).await;
    let durable_task_id = id(&semantic.durable_task.durable_task_id);
    observe(&server, Observation::Pending);
    server.push(serde_json::json!({
        "fixture_request":{"method":"GET","path":"/repos/example/linkwarden/pulls/101"},
        "response":{"fixture_http_status":500,"fixture_http_body":{"message":"unavailable"}}}));
    let capture = Capture::install();

    assert_eq!(
        completed(case, &tasks, semantic).await,
        DurableTaskState::Waiting
    );

    let (continuations, _, live_waits, _, _) = counts(case, &durable_task_id).await;
    assert_eq!(
        (continuations, live_waits),
        (0, 1),
        "the wait is still armed"
    );
    assert_eq!(said(&capture, "dt_wait_recheck_failed"), 1);
    drop(capture);
    server.finish().await;
    fixture.model.finish().await.expect("model cleanup");
}
