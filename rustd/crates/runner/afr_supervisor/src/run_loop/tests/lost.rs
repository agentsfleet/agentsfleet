//! A sandbox the host ends under its run ends that run.

use std::sync::Arc;

use af_core::test_util::trace::Capture;
use af_wire::policy::{ExecutionPolicy, HttpEgress};
use af_wire::runner::NetworkPolicy;
use afr_agent::{AgentEngine, AgentRun, Needs, RunOutput};
use afr_engine::{
    AdmissionBound, Capabilities, Engine, Granted, Limits, Sandbox, SandboxSpec, Sweep, Swept,
};
use afr_guest_client::Unavailable;
use guffbolt::tools::code;

use super::*;
use crate::test_support::{Parking, answer};

/// The failure a run whose sandbox ended under it reports.
const TRANSPORT_LOSS: &str = "transport_loss";
/// The outcome of a run that did not end as the fleet meant it to.
const FLEET_ERROR: &str = "fleet_error";

/// A sandbox that reads ended once built ends its run at the turn's first
/// sandbox-side call: the call answers `sandbox_unavailable` as lost, the run
/// reports the loss with no task transition, and the sandbox is destroyed,
/// never parked.
#[tokio::test(start_paused = true)]
async fn test_a_sandbox_ended_under_its_run_ends_the_run_unavailable() {
    let capture = Capture::install();
    let engine = FakeEngine {
        parking: Parking::Lost,
        ..FakeEngine::default()
    };
    let (parked, destroyed) = (Arc::clone(&engine.parked), Arc::clone(&engine.destroyed));
    let mut rig = rig(healthy, engine, Behaviour::Answer);

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    assert_eq!(rig.lent(), [Some(Unavailable::Lost)]);
    let report = reported(&rig.calls());
    assert_eq!(report[OUTCOME], FLEET_ERROR, "{report}");
    assert_eq!(report[FAILURE_REASON], TRANSPORT_LOSS, "{report}");
    assert_eq!(parked.load(Ordering::SeqCst), 0, "nothing is parked");
    assert_eq!(destroyed.load(Ordering::SeqCst), 1, "destroyed once");
    let lost = capture.only("run_sandbox_lost");
    assert_eq!(lost.field("run_id"), Some(RUN_ID));
}

#[derive(Debug, Default)]
struct BrowserEngine(FakeEngine);

#[async_trait::async_trait]
impl Engine for BrowserEngine {
    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }

    fn has_browser(&self) -> bool {
        true
    }

    fn grant(&self, limits: Limits) -> afr_engine::Result<Granted> {
        self.0.grant(limits)
    }

    fn admission_bound(&self) -> Option<AdmissionBound> {
        self.0.admission_bound()
    }

    async fn prepare(&self, spec: SandboxSpec<'_>) -> afr_engine::Result<Box<dyn Sandbox>> {
        self.0.prepare(spec).await
    }

    async fn sweep(&self, scope: Sweep<'_>) -> afr_engine::Result<Swept> {
        self.0.sweep(scope).await
    }
}

#[derive(Debug)]
struct BrowserUser;

#[async_trait::async_trait]
impl AgentEngine for BrowserUser {
    fn admit(&self, _policy: &ExecutionPolicy<'_>) -> afr_agent::Result<Needs> {
        Ok(Needs { sandbox: true })
    }

    async fn run(&self, run: AgentRun<'_>) -> afr_agent::Result<RunOutput> {
        let refused = run
            .browser
            .unwrap()
            .open("https://example.org/")
            .await
            .unwrap_err();
        assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
        assert_eq!(
            refused.detail,
            "The browser could not start in this sandbox."
        );
        Ok(answer())
    }
}

#[tokio::test(start_paused = true)]
async fn an_unconfirmed_browser_process_ends_the_run_without_capturing_the_workspace() {
    let mut rig = Rig::running(daemon(healthy), FakeEngine::default(), BrowserUser);
    Arc::get_mut(&mut rig.lessee).unwrap().engine = Box::new(BrowserEngine::default());
    let mut assigned = crate::test_support::healthy().assigned;
    assigned.network_policy = NetworkPolicy::AllowAll;
    let mut run = payload(RUN_ID, FLEET_ID);
    run.policy.network_policy.http_egress = HttpEgress::Public;

    rig.run_under(&run, &Egress::assigned(&assigned))
        .await
        .unwrap();

    let calls = rig.calls();
    let report = reported(&calls);
    assert_eq!(report[OUTCOME], FLEET_ERROR);
    assert_eq!(report[FAILURE_REASON], TRANSPORT_LOSS);
    assert_eq!(
        report["failure_detail"],
        "the browser process group did not confirm exit"
    );
    assert_eq!(position(&calls, Verb::Capture), None);
}

#[tokio::test(start_paused = true)]
async fn generated_file_skips_input_copies_and_missing_browser_captures() {
    let mut rig = rig(healthy, FakeEngine::default(), Behaviour::Delivery);
    Arc::get_mut(&mut rig.lessee).unwrap().engine = Box::new(BrowserEngine::default());
    let mut assigned = crate::test_support::healthy().assigned;
    assigned.network_policy = NetworkPolicy::AllowAll;
    let mut run = payload(RUN_ID, FLEET_ID);
    run.policy.network_policy.http_egress = HttpEgress::Public;
    run.event.request_json = r#"{"message":"Send a screenshot"}"#.into();
    run.uploads.push(af_wire::run::RunUpload {
        id: "u-report".to_owned(),
        name: Some("input.txt".to_owned()),
        media_type: "text/plain".to_owned(),
        size_bytes: 5,
        sha256: af_core::etag::sha256_hex(b"hello"),
        url: None,
    });
    rig.run_under(&run, &Egress::assigned(&assigned))
        .await
        .unwrap();
    let calls = rig.calls();
    assert_eq!(position(&calls, Verb::Artifacts), None);
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
}
