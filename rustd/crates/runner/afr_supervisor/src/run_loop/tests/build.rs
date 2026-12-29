//! The build beside the turn: ordinary turns start before the sandbox is
//! ready, but a parent receiving a child patch needs its application result.
//! How a build ends is in `build_endings.rs`; the checks that refuse a
//! run before any model request are in `sandbox.rs`, `egress.rs` and
//! `checkout_failures.rs`.

use std::path::Path;
use std::sync::Arc;

use af_core::test_util::trace::Capture;
use af_wire::credentials::MintCredentialResponse;
use af_wire::policy::{ExecutionPolicy, RepositoryAccess, RepositoryBinding};
use af_wire::run::RunPayload;
use af_wire::subagent_verb::ShareOverlay;
use afr_agent::{AgentEngine, AgentRun, Needs, OverlayOutcome, RunOutput};
use afr_guest_client::Unavailable;
use afr_tools::catalog::GIT;
use tokio::sync::mpsc;

use super::super::EVENT_COMPLETED;
use super::super::build::EVENT_BUILD_FAILED;
use super::*;
use crate::test_support::{Builds, FIXTURE_BRANCH, GRANTED_UNTIL, Sweeps, repository};

/// How long the stalled engine takes to prepare.
const PREPARE_TAKES: Duration = Duration::from_millis(500);
/// How long the token mint takes: past the first renewal, so a renewal the
/// daemon refuses lands while the checkout waits on it.
const MINT_TAKES: Duration = ROUND.saturating_mul(2);
pub(super) const PARKED_UNTIL: &str = "parked_until";
const REPOSITORY: &str = "acme/widget";
const WORKSPACE_ID: &str = "01890a5d-ac96-774b-bcce-b302099a805a";

pub(super) fn stalled() -> FakeEngine {
    FakeEngine {
        prepare_takes: PREPARE_TAKES,
        ..FakeEngine::default()
    }
}

/// An engine whose sandboxes offer `workspace` to the host for checkouts.
pub(super) fn checking_out(workspace: &Path) -> FakeEngine {
    FakeEngine {
        workspace: Some(workspace.to_owned()),
        ..FakeEngine::default()
    }
}

/// A run offering `git`, bound to [`REPOSITORY`] at the fixture branch.
pub(in crate::run_loop) fn bound() -> RunPayload<'static> {
    let mut payload = payload(RUN_ID, FLEET_ID);
    payload.event.workspace_id = WORKSPACE_ID.into();
    payload.policy.tools = vec![GIT.name().into()];
    payload.policy.repository_binding = Some(RepositoryBinding {
        repositories: vec![REPOSITORY.into()],
        access: RepositoryAccess::Write,
        bases: std::collections::BTreeMap::from([(REPOSITORY.into(), FIXTURE_BRANCH.into())]),
        providers: std::collections::BTreeMap::new(),
        origins: std::collections::BTreeMap::new(),
        repair_branch: None,
    });
    payload
}

/// The rig's origin for [`REPOSITORY`], made with one commit.
pub(in crate::run_loop) fn served(rig: &Rig) {
    repository(&rig.origins().join(format!("{REPOSITORY}.git")));
}

/// The daemon mints a token only after [`MINT_TAKES`].
fn late_mint(call: &Call) -> Option<Answer> {
    (call.verb == Verb::Mint).then(|| {
        let minted = MintCredentialResponse {
            token: "ghs_buildTokenNeverInTheWorkspace".into(),
            expires_at: GRANTED_UNTIL,
        };
        Answer::Late(MINT_TAKES, serde_json::to_vec(&minted).unwrap().into())
    })
}

/// [`late_mint`], and every renewal refused: the run is cut mid-checkout.
fn late_mint_and_lost_renewal(call: &Call) -> Option<Answer> {
    late_mint(call).or_else(|| renewal_lost(call))
}

pub(super) fn build_failures(capture: &Capture) -> usize {
    capture
        .events()
        .iter()
        .filter(|event| event.field("event") == Some(EVENT_BUILD_FAILED))
        .count()
}

/// The first model request leaves while the sandbox is still being prepared,
/// a whole prepare before it is ready. The turn's sandbox call waits for the
/// build, then runs in the sandbox it made, and the line carries how long
/// the call was held up.
#[tokio::test(start_paused = true)]
async fn test_first_model_call_starts_before_the_sandbox_is_ready() {
    let capture = Capture::install();
    let (written, mut writes) = mpsc::unbounded_channel();
    let (ready, mut readied) = mpsc::unbounded_channel();
    let engine = FakeEngine {
        written: Some(written),
        ready: Some(ready),
        ..stalled()
    };
    let (began, mut started) = mpsc::unbounded_channel();
    let mut agent = FakeAgent::new(Behaviour::Answer);
    agent.began = Some(began);
    let mut rig = Rig::new(daemon(healthy), engine, agent);

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let began = started.try_recv().unwrap();
    let ready = readied.try_recv().unwrap();
    assert_eq!(ready.duration_since(began), PREPARE_TAKES);
    assert_eq!(rig.lent(), [None], "the call got a guest agent");
    assert!(writes.try_recv().is_ok(), "the call wrote into the sandbox");
    let line = capture.only(EVENT_COMPLETED);
    assert_eq!(
        line.field("sandbox_wait_ms"),
        Some("500"),
        "{:?}",
        line.fields
    );
    assert_eq!(reported(&rig.calls())[OUTCOME], PROCESSED);
}

#[derive(Debug)]
struct Parent;

#[async_trait::async_trait]
impl AgentEngine for Parent {
    fn admit(&self, _policy: &ExecutionPolicy<'_>) -> afr_agent::Result<Needs> {
        Ok(Needs { sandbox: true })
    }

    async fn run(&self, run: AgentRun<'_>) -> afr_agent::Result<RunOutput> {
        // The fake guest refuses to spawn git, so the patch must remain for recovery.
        assert_eq!(
            run.workspace.overlay_results,
            &[vec![OverlayOutcome::ApplyFailed {
                path: ".agentsfleet_overlay_lane-1.patch".into(),
            }]]
        );
        Ok(crate::test_support::answer())
    }
}

#[tokio::test(start_paused = true)]
async fn test_a_parent_receives_the_overlay_result_before_its_first_agent_call() {
    let (written, mut writes) = mpsc::unbounded_channel();
    let engine = FakeEngine {
        written: Some(written),
        ..stalled()
    };
    let mut rig = Rig::running(daemon(healthy), engine, Parent);
    let mut run = payload(RUN_ID, FLEET_ID);
    let patch = "diff --git a/x b/x\n";
    run.share_overlays.push(ShareOverlay {
        child_lane_id: "lane-1".into(),
        role: "worker".into(),
        branch: "agentsfleet/subagent/lane-1".into(),
        checkpoint_id: None,
        diff_patch: Some(patch.into()),
    });
    rig.run(&run).await.unwrap();

    assert_eq!(reported(&rig.calls())[OUTCOME], PROCESSED);
    let (saved, contents) = writes.try_recv().unwrap();
    assert_eq!(saved, ".agentsfleet_overlay_lane-1.patch");
    assert_eq!(contents, patch.as_bytes());
}

/// A build that fails while the turn runs leaves it going: the model answers,
/// its sandbox call reads `prepare`, nothing is parked, and the failure is
/// logged once with its code. The build asked for a sandbox named by the run,
/// and a refusal whose outcome is known sweeps nothing.
#[tokio::test(start_paused = true)]
async fn test_build_failure_leaves_the_run_going() {
    let capture = Capture::install();
    let (naming, mut built) = mpsc::unbounded_channel();
    let (swept, mut sweeps) = mpsc::unbounded_channel();
    let engine = FakeEngine {
        build: Builds::Refused,
        named: Some(naming),
        swept: Some(swept),
        ..stalled()
    };
    let mut rig = rig(healthy, engine, Behaviour::Answer);

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let report = reported(&rig.calls());
    assert_eq!(report[OUTCOME], PROCESSED, "{report}");
    assert!(
        report.get(PARKED_UNTIL).is_none(),
        "nothing is parked: {report}"
    );
    assert_eq!(rig.runs.load(Ordering::SeqCst), 1, "the run went on");
    assert_eq!(rig.lent(), [Some(Unavailable::Prepare)]);
    let failed = capture.only(EVENT_BUILD_FAILED);
    assert_eq!(failed.field("class"), Some(Unavailable::Prepare.as_str()));
    assert_eq!(failed.field("run_id"), Some(RUN_ID));
    assert_eq!(
        failed.field("error_code"),
        Some(af_core::error_code::INTERNAL_OPERATION_FAILED.as_str()),
        "{:?}",
        failed.fields
    );
    assert_eq!(built.try_recv().unwrap().as_str(), RUN_ID);
    assert!(built.try_recv().is_err(), "built once, never retried");
    assert!(sweeps.try_recv().is_err(), "a known refusal sweeps nothing");
}

/// A build whose outcome the engine cannot tell is swept once, by its own
/// identifier, and never built again; the run goes on without a sandbox.
#[tokio::test(start_paused = true)]
async fn test_an_ambiguous_prepare_is_swept_never_retried() {
    let capture = Capture::install();
    let (naming, mut built) = mpsc::unbounded_channel();
    let (swept, mut sweeps) = mpsc::unbounded_channel();
    let engine = FakeEngine {
        build: Builds::Ambiguous,
        named: Some(naming),
        swept: Some(swept),
        ..stalled()
    };
    let mut rig = rig(healthy, engine, Behaviour::Answer);

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    assert_eq!(rig.lent(), [Some(Unavailable::Prepare)]);
    assert_eq!(built.try_recv().unwrap().as_str(), RUN_ID);
    assert!(built.try_recv().is_err(), "built once, never retried");
    let sweep = sweeps.try_recv().unwrap();
    assert_eq!(sweep.as_ref().map(Uuid7::as_str), Some(RUN_ID));
    assert!(sweeps.try_recv().is_err(), "swept once");
    assert!(capture.only("sandbox_swept").field("destroyed").is_some());
}

/// A sweep the engine refuses is told, with the engine's reason, and the run
/// goes on without a sandbox as it does when the sweep works.
#[tokio::test(start_paused = true)]
async fn test_a_sweep_the_engine_refuses_is_logged_and_the_run_goes_on() {
    let capture = Capture::install();
    let engine = FakeEngine {
        build: Builds::Ambiguous,
        sweep: Sweeps::Refused,
        ..stalled()
    };
    let mut rig = rig(healthy, engine, Behaviour::Answer);

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    assert_eq!(rig.lent(), [Some(Unavailable::Prepare)]);
    let failed = capture.only("sandbox_sweep_failed");
    assert_eq!(failed.field("engine"), Some("firecracker"));
    assert!(
        failed
            .field("reason")
            .is_some_and(|reason| reason.contains(crate::test_support::NO_SWEEP)),
        "{failed:?}"
    );
    assert!(
        failed
            .field("error_code")
            .is_some_and(|code| !code.is_empty())
    );
}

/// A renewal refused while the checkout waits on its token stops the build at
/// its next step: the partial sandbox is destroyed once, nothing is parked,
/// nothing is checked out, and a stop logs no build failure.
#[tokio::test(start_paused = true)]
async fn test_partial_checkout_is_never_parked() {
    let capture = Capture::install();
    let workspace = tempfile::tempdir().unwrap();
    let engine = checking_out(workspace.path());
    let parked = Arc::clone(&engine.parked);
    let mut rig = rig(late_mint_and_lost_renewal, engine, Behaviour::Stops);
    served(&rig);

    rig.run(&bound()).await.unwrap();

    let report = reported(&rig.calls());
    assert_eq!(report[FAILURE_REASON], RENEWAL_TERMINATE, "{report}");
    assert!(report.get(PARKED_UNTIL).is_none(), "{report}");
    assert_eq!(rig.destroyed.load(Ordering::SeqCst), 1, "destroyed once");
    assert_eq!(parked.load(Ordering::SeqCst), 0, "never parked");
    assert!(
        std::fs::read_dir(workspace.path())
            .unwrap()
            .next()
            .is_none()
    );
    assert_eq!(rig.lent(), [Some(Unavailable::Stopped)]);
    assert_eq!(build_failures(&capture), 0, "a stop is not a failure");
}

/// An answer that arrives while the checkout is still running cancels the
/// unneeded sandbox build immediately so turn settlement does not wait.
#[tokio::test(start_paused = true)]
async fn test_an_answer_mid_checkout_cancels_the_unneeded_build() {
    let workspace = tempfile::tempdir().unwrap();
    let engine = checking_out(workspace.path());
    let parked = Arc::clone(&engine.parked);
    let mut rig = rig(late_mint, engine, Behaviour::Talks);
    rig.lessee.parks.resize(2);
    served(&rig);

    rig.run(&bound()).await.unwrap();

    let report = reported(&rig.calls());
    assert_eq!(report[OUTCOME], PROCESSED, "{report}");
    assert!(
        report.get(PARKED_UNTIL).is_none(),
        "an unneeded build is not held open just to park: {report}"
    );
    assert_eq!(parked.load(Ordering::SeqCst), 0);
}
