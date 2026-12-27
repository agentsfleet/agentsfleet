//! A task that fixes its pull request across two hosts: what stages the
//! daemon, runs each host and proves the second run built on the first.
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

use af_core::id::Uuid7;
use afd_admin::test_util::DecisionModelFixture;
use afd_fleet::test_util::github::Server;
use afr_engine::{Engine, HostProbe};
use agentsfleetd::supervisor::Supervisor;
use tokio_util::sync::CancellationToken;

use super::failing_check::{fail_check, installation, seal_webhook_secret};
use super::failing_pr::{FIX_ONE, FIX_TWO, FLEET, PullRequest, fixer};
use super::harness::spawn_supervisor;
use super::pr_waits::{confirmed, wait_for_chat_settled, wait_for_drained, wait_for_waiting_on};
use super::unjudged::WaitingJudge;
use super::wait::wait_for_replacement_report;
use crate::custody::Custody;
use crate::e2e::Scenario;
use crate::e2e_runner_tasks::{
    configure_runner, register_replacement_runner, seed_ready_task_on, settle_initial_turn,
};
use crate::fake_model::{Asked, FakeModel, Transcript};

/// A booted host: its engine, its probe, and what releases it once its
/// runner has stopped.
pub(super) type Host = (Box<dyn Engine>, HostProbe, Box<dyn FnOnce() + Send>);

/// Run 1 publishes on the first host and waits on its check; the check fails
/// and wakes the task; run 2 lands on another host, restores run 1's
/// checkpoint and publishes its fix on top of run 1's commit.
pub(super) async fn drive_fix_on_another_host(boot: impl Fn() -> Host) {
    let custody = Custody::from_env().expect("the CI R2 bucket is named");
    let pr = PullRequest::new();
    let github = Server::bearing(crate::definition_install::MINTED_TOKEN, Vec::new()).await;
    let mut supervisor = Supervisor::new();
    let (scene, decision) = stage(&mut supervisor, &custody, &github).await;
    let installation = installation(&scene).await;
    let task = seed_ready_task_on(&scene, FLEET, &pr.target(installation), "run task").await;

    pr.script_first(&github);
    let (model_one, asked_one) = fixer(&FIX_ONE);
    let first = run_host(&scene, &scene.token, &pr, boot(), model_one);
    wait_for_waiting_on(&scene, &task, pr.first(), &github).await;
    wait_for_drained(&scene, &task, &github).await;
    wait_for_chat_settled(&scene, &task, &github).await;
    first.stop().await;

    let (replacement_id, replacement_token) =
        register_replacement_runner(&scene, "kvm-failover-replacement").await;
    configure_runner(&scene, &replacement_id, 2, Some(&decision.model.id)).await;
    pr.script_second(&github);
    let (model_two, asked_two) = fixer(&FIX_TWO);
    let second = run_host(&scene, &replacement_token, &pr, boot(), model_two);
    fail_check(&scene, installation, pr.first()).await;
    // Waiting on run 2's commit first: that wait prints why it never came;
    // the replacement's report is then already in.
    wait_for_waiting_on(&scene, &task, pr.second(), &github).await;
    wait_for_replacement_report(&scene, &task, &replacement_id).await;
    wait_for_drained(&scene, &task, &github).await;
    second.stop().await;

    assert_published(&scene, &task, &pr, replacement_id.clone()).await;
    assert_resumed(&pr, &asked_one, &asked_two);
    configure_runner(&scene, &scene.runner_id, 1, None).await;
    configure_runner(&scene, &replacement_id, 1, None).await;
    decision
        .finish()
        .await
        .expect("decision model fixture cleans up");
    github.finish().await;
    supervisor.shutdown().await;
    scene.cleanup().await;
}

/// A daemon that publishes to `github` and stores in `custody`'s bucket, its
/// fleet installed and its runner able to hold a task run beside a chat run.
async fn stage(
    supervisor: &mut Supervisor,
    custody: &Custody,
    github: &Server,
) -> (Scenario, DecisionModelFixture) {
    let client = github
        .pin(afd_identity::direct(agentsfleetd::serve::CLIENT_TIMEOUT))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .expect("the daemon's pinned GitHub client builds");
    let scene =
        crate::definition_install::install_publishing(supervisor, FLEET, &custody.knobs(), client)
            .await;
    custody
        .seed(&scene)
        .await
        .expect("the bucket's custody seeds");
    seal_webhook_secret(&scene, custody.admin()).await;
    crate::definition_install::seal_kind(
        &scene.booted,
        custody.admin(),
        "decision-typesafe",
        afd_vault::Kind::PlatformKey,
        r#"{"api_key":"kvm-decision-fixture-key"}"#,
        scene.seeded_at,
    )
    .await;
    let decision = DecisionModelFixture::create(&scene.booted.database)
        .await
        .expect("reviewed decision model fixture");
    settle_initial_turn(&scene).await;
    // A task run and the chat run its stop report starts, side by side.
    configure_runner(&scene, &scene.runner_id, 2, Some(&decision.model.id)).await;
    (scene, decision)
}

/// Both publications are confirmed in order: run 1's on the scenario's
/// runner, run 2's on `replacement`, over run 1's commit.
async fn assert_published(scene: &Scenario, task: &Uuid7, pr: &PullRequest, replacement: Uuid7) {
    let (first_tree, second_tree) = pr.trees();
    assert_eq!(
        confirmed(scene, task).await,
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
                replacement,
            ),
        ],
        "run 2 published on another host, on top of run 1's commit"
    );
}

/// Each run asked its model once, and run 2 did so from run 1's restored
/// history, which holds run 1's publication.
fn assert_resumed(pr: &PullRequest, asked_one: &Transcript, asked_two: &Transcript) {
    assert_eq!(
        task_requests(asked_one).len(),
        1,
        "run 1 asked its model once"
    );
    let resumed = task_requests(asked_two);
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
}

/// A runner on `host`, holding `token`, running tasks with `model` and
/// fetching their repository from `pr`'s origin.
fn run_host(
    scene: &Scenario,
    token: &str,
    pr: &PullRequest,
    (engine, probe, release): Host,
    model: FakeModel,
) -> Running {
    let home = tempfile::tempdir().expect("a runner home");
    let stop = CancellationToken::new();
    let runner = spawn_supervisor(
        scene,
        token,
        home.path(),
        engine,
        Box::new(WaitingJudge::over(
            model,
            scene.base.clone(),
            token.to_owned(),
        )),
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
fn task_requests(transcript: &Transcript) -> Vec<Asked> {
    transcript
        .asked()
        .into_iter()
        .filter(|asked| asked.tools.iter().any(|tool| tool == "propose_change"))
        .collect()
}
