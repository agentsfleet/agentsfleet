//! Shared pull request moved-head recovery (`M265_001` §8 Dimensions 8.1 and 8.2).

mod busy_objects;
mod fixture;
mod head_and_recheck_edges;
mod head_edges;
mod liveness_sweeps;
mod recheck_wait_edges;
mod report_edges;
mod same_run_retry;
mod shared_base;

use std::sync::Arc;

use af_wire::durable_task::{DurableTaskEffectState, DurableTaskState};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTaskRefusal};
use serde_json::json;

use self::fixture::{
    BLOB1, BLOB2, H0, H1, H2, T0, T1, T2, assign_task, bind_shared_pr_tasks, effect_input,
    enable_task_runner, report_stopped, seed_checkpoint, settle_chat_run, target_head_tree,
};
use super::{
    super::fixture::{Case, exercise},
    fixture::Decisions,
    github_authority,
};
use afd_fleet::test_util::github::{Server, script_head_check, script_head_moved, script_publish};

/// Dimension 8.1: tasks A and B share one pull request; A publishes; B's publish
/// is refused because the head moved, B's next run starts on A's head, and B's
/// publish lands on top.
#[tokio::test]
async fn test_integration_a_second_task_publishes_after_another_moved_the_head() {
    exercise(second_task_publishes).await;
}

/// Dimension 8.2: a `ready` task whose pull request branch a person moved starts
/// its next run on the new head with its checkpoint preserved; if GitHub is
/// unreachable at that read, the task stays `ready` with head unchanged.
#[tokio::test]
async fn test_integration_a_head_a_person_moved_restarts_the_task_on_it() {
    exercise(person_pushed_head).await;
}

async fn second_task_publishes(case: &Case) {
    let fixture = Decisions::create(case).await;
    let _default = crate::test_integration_run_gates::seed::seed_provider_resolution(
        &case.held.fixtures,
        &case.held.fleet,
    )
    .await;
    enable_task_runner(case, 4).await;
    let [task_a, task_b] = bind_shared_pr_tasks(&fixture, &["fix-a", "fix-b"])
        .await
        .try_into()
        .expect("two shared-PR tasks");
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(tasks.clone()));

    settle_chat_run(&plane, case).await;

    // Assign both tasks concurrently on initial head H0.
    script_head_check(&server, H0);
    let first = assign_task(&plane, case)
        .await
        .expect("first task assigned");
    script_head_check(&server, H0);
    let second = assign_task(&plane, case)
        .await
        .expect("second task assigned");
    let (run_a, run_b) = if first.task.durable_task_id == task_a.as_str() {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(run_a.task.durable_task_id, task_a.as_str());
    assert_eq!(run_b.task.durable_task_id, task_b.as_str());

    // Task A publishes commit H1 (tree T1) on top of H0.
    script_publish(&server, H0, T0, "Zml4", BLOB1, "README.md", T1, H1);
    let input_a = effect_input(case, &run_a, H0, T1, "README.md", "Zml4").await;
    let (receipt_a, replayed) = tasks
        .publish_effect(run_a.durable_run(&case.held.runner), &input_a)
        .await
        .expect("task A publishes on H0");
    assert!(!replayed);
    assert_eq!(receipt_a.state, DurableTaskEffectState::Confirmed);
    assert_eq!(receipt_a.commit.as_deref(), Some(H1));

    // Task B tries to publish on stale H0 -> refused, and B's stored target moves to (H1, T1).
    script_head_moved(&server, H1, T1);
    let input_b1 = effect_input(case, &run_b, H0, T2, "OTHER.md", "Zml4Mg==").await;
    assert_eq!(
        tasks
            .publish_effect(run_b.durable_run(&case.held.runner), &input_b1)
            .await
            .expect_err("task B publish refused on moved head")
            .code(),
        DurableTaskRefusal::StaleState.code()
    );
    let moved_b = tasks
        .read(&case.scope, &task_b)
        .await
        .expect("read task B after moved head");
    assert_eq!(target_head_tree(&moved_b.context.target), Some((H1, T1)));

    // Task B's stale run stops without a checkpoint -> settles Ready on H1 with a continuation.
    report_stopped(&plane, case, &run_b).await;
    let ready_b = tasks
        .read(&case.scope, &task_b)
        .await
        .expect("read task B after settle");
    assert_eq!(ready_b.context.state, DurableTaskState::Ready);
    assert_eq!(ready_b.context.generation, 2);
    assert_eq!(target_head_tree(&ready_b.context.target), Some((H1, T1)));

    // Task B's next run starts on A's head H1 and publishes commit H2 on top of H1.
    script_head_check(&server, H1);
    let run_b2 = assign_task(&plane, case).await.expect("task B2 assigned");
    assert_eq!(run_b2.task.durable_task_id, task_b.as_str());
    assert_eq!(target_head_tree(&run_b2.task.target), Some((H1, T1)));

    script_publish(&server, H1, T1, "Zml4Mg==", BLOB2, "OTHER.md", T2, H2);
    let input_b2 = effect_input(case, &run_b2, H1, T2, "OTHER.md", "Zml4Mg==").await;
    let (receipt_b2, replayed) = tasks
        .publish_effect(run_b2.durable_run(&case.held.runner), &input_b2)
        .await
        .expect("task B publishes on top of A's head");
    assert!(!replayed);
    assert_eq!(receipt_b2.state, DurableTaskEffectState::Confirmed);
    assert_eq!(receipt_b2.commit.as_deref(), Some(H2));

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

async fn person_pushed_head(case: &Case) {
    let fixture = Decisions::create(case).await;
    let _default = crate::test_integration_run_gates::seed::seed_provider_resolution(
        &case.held.fixtures,
        &case.held.fleet,
    )
    .await;
    enable_task_runner(case, 4).await;
    let [task_id] = bind_shared_pr_tasks(&fixture, &["fix-pr"])
        .await
        .try_into()
        .expect("one PR task");
    let checkpoint_id = seed_checkpoint(case, &task_id, H0).await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(tasks.clone()));

    settle_chat_run(&plane, case).await;

    // GitHub unreachable at the pre-issue head read -> stays Ready, head unchanged.
    server.push(json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/pulls/101"},
        "response": {
            "fixture_http_status": 503,
            "fixture_http_body": {"message": "service unavailable"}
        }
    }));
    let none = assign_task(&plane, case).await;
    assert!(
        none.is_none(),
        "unreachable GitHub must not issue a stale run"
    );
    let unchanged = tasks
        .read(&case.scope, &task_id)
        .await
        .expect("read task after outage");
    assert_eq!(unchanged.context.state, DurableTaskState::Ready);
    assert_eq!(target_head_tree(&unchanged.context.target), Some((H0, T0)));
    assert_eq!(
        unchanged.context.checkpoint_id.as_deref(),
        Some(checkpoint_id.as_str())
    );

    // Person pushed H1 (tree T1) -> next run starts on H1 while keeping checkpoint at H0.
    script_head_moved(&server, H1, T1);
    let assigned = assign_task(&plane, case)
        .await
        .expect("task assigned on moved head");
    assert_eq!(assigned.task.durable_task_id, task_id.as_str());
    assert_eq!(target_head_tree(&assigned.task.target), Some((H1, T1)));
    assert_eq!(
        assigned.task.checkpoint_id.as_deref(),
        Some(checkpoint_id.as_str())
    );
    assert_eq!(assigned.task.checkpoint_commit_oid.as_deref(), Some(H0));
    assert_eq!(assigned.task.moved_head(), Some(H1));

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}
