//! End-to-end KVM proofs for durable task concurrency, task-row failover and a
//! task that fixes its pull request on another host.
#![cfg_attr(
    not(target_os = "linux"),
    expect(
        dead_code,
        reason = "KVM entry points run on Linux; drivers stay typechecked on every host"
    )
)]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

mod another_host;
mod failing_check;
mod failing_pr;
mod harness;
mod pr_waits;
mod unjudged;
mod wait;

use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::time::Duration;

use afr_engine::{Engine, HostProbe};
use agentsfleetd::supervisor::Supervisor;
use tokio_util::sync::CancellationToken;

use crate::e2e::scenario_with_provider;
#[cfg(target_os = "linux")]
use crate::e2e_runner_tasks::register_replacement_runner;
use crate::e2e_runner_tasks::{configure_runner, settle_initial_turn};
use crate::test_integration_tenant_registry::provider_granting;
use harness::{STATUS_ANSWER, TaskHarness, seed_ready_task, spawn_supervisor};
#[cfg(target_os = "linux")]
use wait::{POLL, thread_fence, wait_for_replacement_active, wait_for_replacement_report};
use wait::{
    send_status_steer, wait_for_active_task_runs, wait_for_entered, wait_for_reported_tasks,
    wait_for_turn_processed,
};

async fn drive_status_while_two_tasks_work(engine: Box<dyn Engine>, probe: HostProbe) {
    let mut supervisor = Supervisor::new();
    let provider = provider_granting("fleet:read fleet:write").await;
    let scene = scenario_with_provider(&mut supervisor, Some(&provider)).await;
    settle_initial_turn(&scene).await;
    let decision = afd_admin::test_util::DecisionModelFixture::create(&scene.booted.database)
        .await
        .expect("reviewed decision model fixture");
    configure_runner(&scene, &scene.runner_id, 3, Some(&decision.model.id)).await;
    let t1 = seed_ready_task(&scene, "lint-fixer").await;
    let t2 = seed_ready_task(&scene, "test-fixer").await;

    let agent = TaskHarness::holding();
    let tasks_live = Arc::clone(&agent.tasks_live);
    let task_entered = Arc::clone(&agent.task_entered);
    let release = agent.release_tasks.clone();
    let seen_titles = Arc::clone(&agent.seen_task_titles);
    let home = tempfile::tempdir().expect("storage home");
    let shutdown = CancellationToken::new();
    let runner = spawn_supervisor(
        &scene,
        &scene.token,
        home.path(),
        engine,
        Box::new(agent),
        probe,
        None,
        shutdown.clone(),
    );

    wait_for_entered(&tasks_live, &task_entered, 2).await;
    wait_for_active_task_runs(&scene, 2).await;
    let steer_turn = send_status_steer(&scene).await;
    wait_for_turn_processed(&scene, &steer_turn).await;
    assert_eq!(
        crate::reads::event_column(&scene, &steer_turn, "answer_text")
            .await
            .as_deref(),
        Some(STATUS_ANSWER)
    );
    wait_for_active_task_runs(&scene, 2).await;
    let mut titles = seen_titles.lock().expect("title lock").clone();
    titles.sort();
    assert_eq!(titles, vec!["lint-fixer", "test-fixer"]);

    release.cancel();
    wait_for_reported_tasks(&scene, &[t1, t2]).await;
    shutdown.cancel();
    runner
        .await
        .expect("runner joins")
        .expect("runner exits cleanly");
    configure_runner(&scene, &scene.runner_id, 1, None).await;
    decision
        .finish()
        .await
        .expect("decision model fixture cleans up");
    supervisor.shutdown().await;
    scene.cleanup().await;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_rust_runner_status_answered_while_two_tasks_work() {
    use afr_engine_firecracker::test_util::KvmHost;

    let KvmHost {
        engine,
        probe,
        guard,
    } = crate::kvm_host::boot();
    Box::pin(drive_status_while_two_tasks_work(Box::new(engine), probe)).await;
    assert_eq!(guard.left(), Vec::<std::path::PathBuf>::new());
    assert_eq!(guard.monitors(), Vec::<u32>::new());
    guard.close().expect("toolbox unmounts");
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_rust_runner_lost_runner_task_row_fails_over() {
    use afr_engine_firecracker::test_util::KvmHost;

    let mut supervisor = Supervisor::new();
    let scene = crate::e2e_clock::scenario(&mut supervisor).await;
    settle_initial_turn(&scene).await;
    configure_runner(&scene, &scene.runner_id, 2, None).await;
    let (replacement_id, replacement_token) =
        register_replacement_runner(&scene, "kvm-failover-replacement").await;
    let durable_task_id = seed_ready_task(&scene, "failover-task").await;
    let fleet_fence_before = thread_fence(&scene, &scene.fleet).await;

    let KvmHost {
        engine: engine_one,
        probe: probe_one,
        guard: host_one,
    } = crate::kvm_host::boot();
    let home_one = tempfile::tempdir().expect("runner 1 home");
    let harness_one = TaskHarness::holding();
    let entered_one = Arc::clone(&harness_one.task_entered);
    let live_one = Arc::clone(&harness_one.tasks_live);
    let runner_one = spawn_supervisor(
        &scene,
        &scene.token,
        home_one.path(),
        Box::new(engine_one),
        Box::new(harness_one),
        probe_one,
        None,
        CancellationToken::new(),
    );
    wait_for_entered(&live_one, &entered_one, 1).await;
    wait_for_active_task_runs(&scene, 1).await;
    let task_fence_before = thread_fence(&scene, &durable_task_id).await;
    assert_eq!(thread_fence(&scene, &scene.fleet).await, fleet_fence_before);

    runner_one.abort();
    let _aborted = runner_one.await;
    let reap = tokio::time::Instant::now() + Duration::from_secs(10);
    while !host_one.monitors().is_empty() && tokio::time::Instant::now() < reap {
        tokio::time::sleep(POLL).await;
    }
    host_one.close().expect("runner 1 host guard closes");

    tokio::time::sleep(crate::e2e_clock::RUN_TTL + Duration::from_secs(2)).await;

    let KvmHost {
        engine: engine_two,
        probe: probe_two,
        guard: host_two,
    } = crate::kvm_host::boot();
    let home_two = tempfile::tempdir().expect("runner 2 home");
    let harness_two = TaskHarness::holding();
    let entered_two = Arc::clone(&harness_two.task_entered);
    let live_two = Arc::clone(&harness_two.tasks_live);
    let rehost_two = harness_two.release_tasks.clone();
    let shutdown_two = CancellationToken::new();
    let runner_two = spawn_supervisor(
        &scene,
        &replacement_token,
        home_two.path(),
        Box::new(engine_two),
        Box::new(harness_two),
        probe_two,
        None,
        shutdown_two.clone(),
    );
    wait_for_entered(&live_two, &entered_two, 1).await;
    wait_for_replacement_active(&scene, &durable_task_id, &replacement_id).await;
    assert!(thread_fence(&scene, &durable_task_id).await > task_fence_before);
    assert_eq!(thread_fence(&scene, &scene.fleet).await, fleet_fence_before);
    rehost_two.cancel();
    wait_for_replacement_report(&scene, &durable_task_id, &replacement_id).await;

    shutdown_two.cancel();
    runner_two
        .await
        .expect("runner 2 joins")
        .expect("runner 2 stops cleanly");
    assert_eq!(host_two.left(), Vec::<std::path::PathBuf>::new());
    assert_eq!(host_two.monitors(), Vec::<u32>::new());
    host_two.close().expect("runner 2 host guard closes");
    supervisor.shutdown().await;
    scene.cleanup().await;
}

/// Run 1 publishes on the first host and waits on its check; the check fails
/// and wakes the task; run 2 lands on another host, restores run 1's
/// checkpoint and publishes its fix on top of run 1's commit.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_rust_runner_task_resumes_on_another_host_to_fix_its_failing_pull_request()
{
    use afr_engine_firecracker::test_util::KvmHost;

    Box::pin(another_host::drive_fix_on_another_host(
        || -> another_host::Host {
            let KvmHost {
                engine,
                probe,
                guard,
            } = crate::kvm_host::boot();
            let release = move || {
                assert_eq!(guard.left(), Vec::<std::path::PathBuf>::new());
                assert_eq!(guard.monitors(), Vec::<u32>::new());
                guard.close().expect("the host guard closes");
            };
            (Box::new(engine), probe, Box::new(release))
        },
    ))
    .await;
}
