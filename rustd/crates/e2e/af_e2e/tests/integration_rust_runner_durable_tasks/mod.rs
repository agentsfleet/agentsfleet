//! End-to-end KVM proofs for durable task concurrency, task-row failover and a
//! task that fixes its pull request on another host (`M265_001` §4 Dimensions
//! 4.8 and 4.9, §8 Dimension 8.4).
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

mod failing_pr;
mod harness;
mod wait;

use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::time::Duration;

use afr_engine::{Engine, HostProbe};
use agentsfleetd::supervisor::Supervisor;
use tokio_util::sync::CancellationToken;

use afd_fleet::test_util::github::Server;

use crate::e2e::scenario_with_provider;
use crate::integration_tenant_registry::provider_granting;
use failing_pr::{
    FIX_ONE, FIX_TWO, FLEET, GITHUB_TIMEOUT, PullRequest, Unjudged, confirmed, fail_check, fixer,
    installation, seal_webhook_secret, wait_for_blocked_on, wait_for_chat_settled,
    wait_for_drained,
};
use harness::{
    STATUS_ANSWER, TaskHarness, configure_runner, seed_ready_task, seed_ready_task_on,
    settle_initial_turn, spawn_supervisor,
};
#[cfg(target_os = "linux")]
use wait::{POLL, thread_fence, wait_for_replacement_active};
use wait::{register_replacement_runner, wait_for_replacement_report};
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
async fn integration_rust_runner_status_answered_while_two_tasks_work() {
    use afr_engine_firecracker::test_util::KvmHost;

    let KvmHost {
        engine,
        probe,
        lease,
    } = crate::kvm_host::boot();
    Box::pin(drive_status_while_two_tasks_work(Box::new(engine), probe)).await;
    assert_eq!(lease.left(), Vec::<std::path::PathBuf>::new());
    assert_eq!(lease.monitors(), Vec::<u32>::new());
    lease.close().expect("toolbox unmounts");
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_rust_runner_lost_runner_task_row_fails_over() {
    use afr_engine_firecracker::test_util::KvmHost;

    let mut supervisor = Supervisor::new();
    let scene = crate::e2e_clock::scenario(&mut supervisor).await;
    settle_initial_turn(&scene).await;
    configure_runner(&scene, &scene.runner_id, 2, None).await;
    let (replacement_id, replacement_token) = register_replacement_runner(&scene).await;
    let durable_task_id = seed_ready_task(&scene, "failover-task").await;
    let fleet_fence_before = thread_fence(&scene, &scene.fleet).await;

    let KvmHost {
        engine: engine_one,
        probe: probe_one,
        lease: lease_one,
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
    while !lease_one.monitors().is_empty() && tokio::time::Instant::now() < reap {
        tokio::time::sleep(POLL).await;
    }
    lease_one.close().expect("runner 1 host lease closes");

    tokio::time::sleep(crate::e2e_clock::RUN_TTL + Duration::from_secs(2)).await;

    let KvmHost {
        engine: engine_two,
        probe: probe_two,
        lease: lease_two,
    } = crate::kvm_host::boot();
    let home_two = tempfile::tempdir().expect("runner 2 home");
    let harness_two = TaskHarness::holding();
    let entered_two = Arc::clone(&harness_two.task_entered);
    let live_two = Arc::clone(&harness_two.tasks_live);
    let release_two = harness_two.release_tasks.clone();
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
    release_two.cancel();
    wait_for_replacement_report(&scene, &durable_task_id, &replacement_id).await;

    shutdown_two.cancel();
    runner_two
        .await
        .expect("runner 2 joins")
        .expect("runner 2 stops cleanly");
    assert_eq!(lease_two.left(), Vec::<std::path::PathBuf>::new());
    assert_eq!(lease_two.monitors(), Vec::<u32>::new());
    lease_two.close().expect("runner 2 host lease closes");
    supervisor.shutdown().await;
    scene.cleanup().await;
}

/// A booted host: its engine, its probe, and what releases it once its
/// runner has stopped.
type Host = (Box<dyn Engine>, HostProbe, Box<dyn FnOnce() + Send>);

/// Dimension 8.4: run 1 publishes on the first host and blocks waiting on its
/// check; the check fails and wakes the task; run 2 lands on another host,
/// restores run 1's checkpoint and publishes its fix on top of run 1's commit.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_rust_runner_task_resumes_on_another_host_to_fix_its_failing_pull_request() {
    use afr_engine_firecracker::test_util::KvmHost;

    Box::pin(drive_fix_on_another_host(|| -> Host {
        let KvmHost {
            engine,
            probe,
            lease,
        } = crate::kvm_host::boot();
        let release = move || {
            assert_eq!(lease.left(), Vec::<std::path::PathBuf>::new());
            assert_eq!(lease.monitors(), Vec::<u32>::new());
            lease.close().expect("the host lease closes");
        };
        (Box::new(engine), probe, Box::new(release))
    }))
    .await;
}

async fn drive_fix_on_another_host(boot: impl Fn() -> Host) {
    let custody = crate::custody::Custody::from_env().expect("the CI R2 bucket is named");
    let pr = PullRequest::new();
    let github = Server::bearing(crate::definition_install::MINTED_TOKEN, Vec::new()).await;
    let client = github
        .pin(afd_identity::direct(GITHUB_TIMEOUT))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .expect("the daemon's pinned GitHub client builds");
    let mut supervisor = Supervisor::new();
    let scene = crate::definition_install::install_publishing(
        &mut supervisor,
        FLEET,
        &custody.knobs(),
        client,
    )
    .await;
    custody
        .seed(&scene)
        .await
        .expect("the bucket's custody seeds");
    seal_webhook_secret(&scene, custody.admin()).await;
    settle_initial_turn(&scene).await;
    // A task run and the chat run its stop report starts, side by side.
    configure_runner(&scene, &scene.runner_id, 2, None).await;
    let installation = installation(&scene).await;
    pr.script(&github);
    let task = seed_ready_task_on(&scene, FLEET, &pr.target(installation)).await;

    let (model_one, asked_one) = fixer(&FIX_ONE);
    let first = run_host(&scene, &scene.token, &pr, boot(), model_one);
    wait_for_blocked_on(&scene, &task, pr.first(), &github).await;
    wait_for_chat_settled(&scene, &task, &github).await;
    first.stop().await;

    let (replacement_id, replacement_token) = register_replacement_runner(&scene).await;
    let (model_two, asked_two) = fixer(&FIX_TWO);
    let second = run_host(&scene, &replacement_token, &pr, boot(), model_two);
    fail_check(&scene, installation, pr.first()).await;
    // Blocked on run 2's commit first: that wait prints why it never came;
    // the replacement's report is then already in.
    wait_for_blocked_on(&scene, &task, pr.second(), &github).await;
    wait_for_replacement_report(&scene, &task, &replacement_id).await;
    wait_for_drained(&scene, &task, &github).await;
    second.stop().await;

    let (first_tree, second_tree) = pr.trees();
    assert_eq!(
        confirmed(&scene, &task).await,
        vec![
            (
                pr.base().to_owned(),
                first_tree.to_owned(),
                pr.first().to_owned(),
                scene.runner_id.clone(),
            ),
            (
                pr.first().to_owned(),
                second_tree.to_owned(),
                pr.second().to_owned(),
                replacement_id,
            ),
        ],
        "run 2 published on another host, on top of run 1's commit"
    );
    assert_eq!(
        task_requests(&asked_one).len(),
        1,
        "run 1 asked its model once"
    );
    let resumed = task_requests(&asked_two);
    assert_eq!(resumed.len(), 1, "run 2 asked its model once");
    let resumed = resumed.first().expect("run 2's request");
    assert!(
        resumed
            .user
            .iter()
            .any(|text| text.starts_with("Resume the accepted objective")),
        "run 2 resumed its restored history: {:?}",
        resumed.user
    );
    assert!(
        resumed
            .results
            .iter()
            .any(|result| result.contains(pr.first())),
        "run 2's restored history holds run 1's publication: {:?}",
        resumed.results
    );
    github.finish().await;
    supervisor.shutdown().await;
    scene.cleanup().await;
}

/// A runner on `host`, holding `token`, running tasks with `model` and
/// fetching their repository from `pr`'s origin.
fn run_host(
    scene: &crate::e2e::Scenario,
    token: &str,
    pr: &PullRequest,
    (engine, probe, release): Host,
    model: crate::fake_model::FakeModel,
) -> Running {
    let home = tempfile::tempdir().expect("a runner home");
    let stop = CancellationToken::new();
    let runner = spawn_supervisor(
        scene,
        token,
        home.path(),
        engine,
        Box::new(Unjudged::over(model)),
        probe,
        Some(pr.origin.clone()),
        stop.clone(),
    );
    Running {
        runner,
        stop,
        release,
        _home: home,
    }
}

/// A runner [`run_host`] started.
struct Running {
    runner: tokio::task::JoinHandle<afr_supervisor::Result<()>>,
    stop: CancellationToken,
    release: Box<dyn FnOnce() + Send>,
    _home: tempfile::TempDir,
}

impl Running {
    /// Stops the runner, then releases its host.
    async fn stop(self) {
        self.stop.cancel();
        self.runner
            .await
            .expect("the runner joins")
            .expect("the runner stops cleanly");
        (self.release)();
    }
}

/// The requests a task run made of `transcript`'s model: the ones offered
/// `propose_change`.
fn task_requests(transcript: &crate::fake_model::Transcript) -> Vec<crate::fake_model::Asked> {
    transcript
        .asked()
        .into_iter()
        .filter(|asked| asked.tools.iter().any(|tool| tool == "propose_change"))
        .collect()
}
