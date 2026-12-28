#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::sync::Arc;
use std::sync::atomic::Ordering;

use af_core::error_code;
use af_core::test_util::trace::Capture;
use af_wire::inference::InferenceApi;
use af_wire::policy::ExecutionPolicy;
use af_wire::reasoning::Effort;
use af_wire::run::RunPayload;
use afr_agent::{AgentEngine, AgentRun, Needs, RunOutput};
use afr_guest_client::Unavailable;
use afr_tools::catalog::{FILE_READ, FLEET_STEER, HTTP_REQUEST, UPDATE_PLAN};

use super::{
    DETAIL_CONFIGURATION, DETAIL_UNHOSTED, DETAIL_UNHOSTED_PROVIDER, EVENT_UNHOSTED,
    EVENT_UNHOSTED_PROVIDER,
};
use crate::client::{Call, Verb};
use crate::error;
use crate::test_support::{
    Answer, Behaviour, FAILURE_REASON, FLEET_ID, FakeAgent, FakeEngine, OUTCOME, PROCESSED,
    RENEWAL_TERMINATE, RUN_ID, RUNNER_CRASH, Rig, STARTUP_POSTURE, daemon, payload, position,
    reported,
};

/// The report field a failure's detail rides in.
const FAILURE_DETAIL: &str = "failure_detail";
/// The log field naming what a refused run asked for.
const FIELD_NAME: &str = "name";
/// The log field carrying the registry code.
const FIELD_ERROR_CODE: &str = "error_code";

/// A refused run reached no model.
fn assert_no_model_call(rig: &Rig) {
    assert_eq!(rig.runs.load(Ordering::SeqCst), 0, "no model call was made");
}

fn rig() -> Rig {
    behaving(Behaviour::Answer, |_| None)
}

fn behaving(behaviour: Behaviour, special: fn(&Call) -> Option<Answer>) -> Rig {
    Rig::new(
        daemon(special),
        FakeEngine::default(),
        FakeAgent::new(behaviour),
    )
}

/// The test run, offering exactly `tools`.
fn offering(tools: &[&'static str]) -> RunPayload<'static> {
    let mut run = payload(RUN_ID, FLEET_ID);
    run.policy.tools = tools.iter().map(|&tool| tool.into()).collect();
    run
}

#[tokio::test(start_paused = true)]
async fn test_unhosted_tool_refuses_run() {
    let capture = Capture::install();
    let mut rig = rig();

    rig.run(&offering(&[HTTP_REQUEST.name(), FLEET_STEER.name()]))
        .await
        .unwrap();

    let calls = rig.calls();
    let report = reported(&calls);
    assert_eq!(report[FAILURE_REASON], STARTUP_POSTURE);
    assert_eq!(report[FAILURE_DETAIL], DETAIL_UNHOSTED);
    assert_no_model_call(&rig);
    assert_eq!(
        rig.prepared.load(Ordering::SeqCst),
        0,
        "no sandbox was built"
    );
    assert_eq!(
        position(&calls, Verb::Load),
        None,
        "refused before anything was prepared for it"
    );
    let refused = capture.only(EVENT_UNHOSTED);
    assert_eq!(refused.level, tracing::Level::ERROR);
    assert_eq!(refused.field(FIELD_NAME), Some(FLEET_STEER.name()));
    assert_eq!(refused.field("run_id"), Some(RUN_ID));
    assert_eq!(
        refused.field(FIELD_ERROR_CODE),
        Some(error_code::AGENTSFLEET_INVALID_CONFIG.as_str())
    );
}

#[tokio::test(start_paused = true)]
async fn test_run_without_sandbox_tools_starts_no_sandbox() {
    let mut rig = rig();
    rig.run(&offering(&[HTTP_REQUEST.name()])).await.unwrap();
    assert_eq!(rig.prepared.load(Ordering::SeqCst), 0);
    assert_eq!(rig.runs.load(Ordering::SeqCst), 1, "the turn still ran");
    assert_eq!(
        rig.lent(),
        [Some(Unavailable::NoSandbox)],
        "its sandbox source answers that there is none"
    );

    let mut rig = self::rig();
    rig.run(&offering(&[UPDATE_PLAN.name(), FILE_READ.name()]))
        .await
        .unwrap();
    assert_eq!(rig.prepared.load(Ordering::SeqCst), 1);
    assert_eq!(rig.destroyed.load(Ordering::SeqCst), 1);
    assert_eq!(reported(&rig.calls())[OUTCOME], PROCESSED);
}

#[tokio::test(start_paused = true)]
async fn a_supervisor_only_run_reports_its_memory() {
    let mut rig = rig();

    rig.run(&offering(&[])).await.unwrap();

    let calls = rig.calls();
    assert_eq!(rig.prepared.load(Ordering::SeqCst), 0);
    assert_eq!(reported(&calls)["memory"][0]["key"], "k");
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
}

#[tokio::test(start_paused = true)]
async fn should_end_a_supervisor_only_run_when_its_renewal_is_lost() {
    let renewal_lost: fn(&Call) -> Option<Answer> = |call| {
        matches!(call.verb, Verb::Heartbeat | Verb::Renew)
            .then(|| Answer::Fail(error::refused(call.verb, 409, None)))
    };
    let mut rig = behaving(Behaviour::Hang, renewal_lost);

    rig.run(&offering(&[UPDATE_PLAN.name()])).await.unwrap();

    assert_eq!(reported(&rig.calls())[FAILURE_REASON], RENEWAL_TERMINATE);
    assert_eq!(rig.prepared.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn should_catch_a_panicking_engine_on_a_supervisor_only_run() {
    let capture = Capture::install();
    let mut rig = behaving(Behaviour::Panic, |_| None);

    rig.run(&offering(&[UPDATE_PLAN.name()])).await.unwrap();

    assert_eq!(reported(&rig.calls())[FAILURE_REASON], RUNNER_CRASH);
    assert_eq!(rig.prepared.load(Ordering::SeqCst), 0);
    assert_eq!(
        rig.destroyed.load(Ordering::SeqCst),
        0,
        "nothing to tear down"
    );
    assert_eq!(capture.only("engine_panicked").level, tracing::Level::ERROR);
}

#[tokio::test(start_paused = true)]
async fn a_run_without_saved_inference_settings_is_refused_before_anything_starts() {
    let capture = Capture::install();
    let mut rig = rig();
    let mut refused_run = offering(&[UPDATE_PLAN.name()]);
    refused_run.policy.provider = UNSPOKEN_PROVIDER.into();
    refused_run.policy.inference = None;

    rig.run(&refused_run).await.unwrap();

    let calls = rig.calls();
    let report = reported(&calls);
    assert_eq!(report[FAILURE_REASON], STARTUP_POSTURE);
    assert_eq!(report[FAILURE_DETAIL], DETAIL_UNHOSTED_PROVIDER);
    assert_no_model_call(&rig);
    assert_eq!(position(&calls, Verb::Load), None);
    let refused = capture.only(EVENT_UNHOSTED_PROVIDER);
    assert_eq!(refused.level, tracing::Level::ERROR);
    assert_eq!(refused.field(FIELD_NAME), Some(UNSPOKEN_PROVIDER));
    assert_eq!(
        refused.field(FIELD_ERROR_CODE),
        Some(error_code::AGENTSFLEET_INVALID_CONFIG.as_str())
    );
}

/// Provider labels alone cannot supply missing inference configuration.
const UNSPOKEN_PROVIDER: &str = "bedrock";

#[tokio::test(start_paused = true)]
async fn a_private_persisted_endpoint_refuses_the_run_before_any_model_or_sandbox() {
    let capture = Capture::install();
    let mut rig = rig();
    let mut refused_run = offering(&[UPDATE_PLAN.name()]);
    refused_run.policy.inference.as_mut().unwrap().base_url = PRIVATE_URL.into();

    rig.run(&refused_run).await.unwrap();

    let calls = rig.calls();
    let report = reported(&calls);
    assert_eq!(report[FAILURE_REASON], STARTUP_POSTURE);
    assert_eq!(
        report[FAILURE_DETAIL], DETAIL_CONFIGURATION,
        "invalid settings are a configuration refusal"
    );
    assert_no_model_call(&rig);
    assert_eq!(position(&calls, Verb::Load), None);
    let refused = capture.only(EVENT_UNHOSTED);
    assert_eq!(refused.level, tracing::Level::ERROR);
    assert_eq!(refused.field(FIELD_NAME), None);
    assert_eq!(
        refused.field(FIELD_ERROR_CODE),
        Some(error_code::AGENTSFLEET_INVALID_CONFIG.as_str())
    );
}

/// The URL of a self-hosted endpoint at a loopback literal, which this runner
/// never dials whatever the policy allows.
const PRIVATE_URL: &str = "https://127.0.0.1/v1";

#[tokio::test(start_paused = true)]
async fn an_unsupported_effort_reports_the_recovery_before_sandbox_startup() {
    let capture = Capture::install();
    let mut rig = rig();
    let mut run = offering(&[FILE_READ.name()]);
    let inference = run.policy.inference.as_mut().unwrap();
    inference.api = InferenceApi::Responses;
    inference.dialect = None;
    run.policy.reasoning_effort = Some(Effort::High);

    rig.run(&run).await.unwrap();

    let calls = rig.calls();
    let report = reported(&calls);
    assert_eq!(report[FAILURE_REASON], STARTUP_POSTURE);
    assert_eq!(
        report[FAILURE_DETAIL],
        "The selected model does not support this reasoning effort. Choose a supported effort or use the model default, then retry."
    );
    assert_eq!(
        rig.prepared.load(Ordering::SeqCst),
        0,
        "no sandbox was built"
    );
    assert_eq!(position(&calls, Verb::Load), None);
    assert_no_model_call(&rig);
    assert_eq!(
        capture
            .only("reasoning_effort_refused")
            .field(FIELD_ERROR_CODE),
        Some(error_code::AGENTSFLEET_INVALID_CONFIG.as_str())
    );
}

/// The status the nameless refusal below carries.
const NAMELESS_STATUS: u16 = 503;

/// An engine whose admission refuses for a reason naming no tool, provider
/// or endpoint.
#[derive(Debug)]
struct NamelessRefusal;

#[async_trait::async_trait]
impl AgentEngine for NamelessRefusal {
    fn admit(&self, _policy: &ExecutionPolicy<'_>) -> afr_agent::Result<Needs> {
        Err(af_providers::Error::refused(NAMELESS_STATUS).into())
    }

    async fn run(&self, _run: AgentRun<'_>) -> afr_agent::Result<RunOutput> {
        unreachable!("a refused run runs no turn")
    }
}

#[tokio::test(start_paused = true)]
async fn a_refusal_naming_nothing_still_ends_the_run_before_anything_starts() {
    let capture = Capture::install();
    let mut rig = rig();
    let Some(lessee) = Arc::get_mut(&mut rig.lessee) else {
        unreachable!("the rig holds the only handle on its lessee");
    };
    lessee.agent = Box::new(NamelessRefusal);

    rig.run(&offering(&[UPDATE_PLAN.name()])).await.unwrap();

    let calls = rig.calls();
    let report = reported(&calls);
    assert_eq!(report[FAILURE_REASON], STARTUP_POSTURE);
    assert_eq!(report[FAILURE_DETAIL], DETAIL_CONFIGURATION);
    assert_eq!(position(&calls, Verb::Load), None);
    let refused = capture.only(EVENT_UNHOSTED);
    assert_eq!(refused.level, tracing::Level::ERROR);
    assert_eq!(refused.field(FIELD_NAME), None, "there is nothing to name");
    let code = af_providers::Error::refused(NAMELESS_STATUS).code();
    assert_eq!(refused.field(FIELD_ERROR_CODE), Some(code.as_str()));
}
