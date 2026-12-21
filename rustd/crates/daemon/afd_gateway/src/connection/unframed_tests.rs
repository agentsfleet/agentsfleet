//! Which assignments are too large for one frame, and the failure report a
//! run that was never sent earns.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use af_validate::TEXT_MAX_CHARS;
use af_wire::protocol::MESSAGE_BYTES_MAX;
use af_wire::report::{FailureClass, Outcome};
use serde_json::{Value, json};

use super::{Cause, Message, Remedy, Unsent, detail, record_unsent_release};

/// A fleet run's assignment, as the daemon frames one.
const RUN: &str = r#"{"type":"run","run":{"kind":"fleet","run_id":"0190d5c2-7e1a-7000-8000-00000000e001","fencing_token":4,"run_expires_at":"1970-01-01T00:00:00.931Z","event":{"turn_id":"0190d5c2-7e1a-7000-8000-00000000e002","fleet_id":"fleet_id","workspace_id":"workspace_id","actor":"steer:user_1","event_type":"chat","request_json":"{\"message\":\"hi\"}","created_at":"1970-01-01T00:00:00.426Z"},"policy":{"network_policy":{"allow":["allow"]},"tools":["tools"],"secrets_map":{"secrets_map":"secrets_map"},"mintable":[{"name":"name","integration":"integration"}],"provider":"provider","api_key":"api_key","inference_host":"inference_host","base_url":"base_url","repository_binding":{"repositories":["repositories"],"access":"read","bases":{"repositories":"main"}},"context":{"tool_window":141,"memory_checkpoint_every":26,"stage_chunk_threshold":0.75,"model":"model","context_cap_tokens":499}},"name":"support-triage","history":[],"resume_park":false,"resume_from_checkpoint":false,"inputs_waiting":false,"owner":{"kind":"fleet","fleet_id":"fleet_id"}}}"#;

/// [`RUN`] whose turn carries `message`.
fn run_with(message: &str) -> String {
    let mut document: Value = serde_json::from_str(RUN).expect("the fixture is JSON");
    *document
        .pointer_mut("/run/event/request_json")
        .expect("the fixture carries a message") = json!(json!({ "message": message }).to_string());
    serde_json::to_string(&document).expect("the fixture serializes")
}

/// An assignment that fits one frame is sent as it always was.
#[test]
fn a_run_that_fits_its_frame_is_not_failed() {
    let framed = run_with("Triage the support queue.");
    let message: Message<'_> = serde_json::from_str(&framed).expect("a run frame");
    assert!(Unsent::fits(&message));
}

/// The most text the routes accept still fits one frame, so the run is sent.
/// A three-byte character fills the message's UTF-8; a control character
/// fills its JSON escape, six bytes, and seven once the message's own JSON is
/// quoted again inside the frame.
#[test]
fn a_run_carrying_a_ceiling_message_is_framed() {
    for (character, every_text) in [('界', 3_145_728), ('\u{1}', 7_340_032)] {
        let ceiling: String = std::iter::repeat_n(character, TEXT_MAX_CHARS).collect();
        let framed = run_with(&ceiling);
        let message: Message<'_> = serde_json::from_str(&framed).expect("a run frame");
        assert!(Unsent::fits(&message), "{character:?}");
        let bytes = af_validate::serialized_len(&message).expect("the frame measures");
        assert!(
            bytes > every_text,
            "{character:?}: the message rides the frame: {bytes}"
        );
        assert!(bytes <= MESSAGE_BYTES_MAX, "{character:?}: {bytes}");
    }
}

/// A message that alone fills the frame pushes the assignment past it: the
/// run is named for failing, under the fence the assignment raised.
#[test]
fn a_run_past_its_frame_is_named_for_failing() {
    let unframed = run_with(&"x".repeat(MESSAGE_BYTES_MAX));
    let message: Message<'_> = serde_json::from_str(&unframed).expect("a run frame");
    assert!(!Unsent::fits(&message));
    let run = match &message {
        Message::Run { run } => Some(run),
        _ => None,
    }
    .expect("the fixture is a run frame");
    assert_eq!(
        Unsent::of(run),
        Unsent {
            run_id: "0190d5c2-7e1a-7000-8000-00000000e001".to_owned(),
            turn_id: "0190d5c2-7e1a-7000-8000-00000000e002".to_owned(),
            fencing_token: 4,
        }
    );
}

/// The failure report fails the run under the new class and names the code.
#[test]
fn the_failure_report_names_its_class_and_code() {
    let fleet = Unsent {
        run_id: "run".to_owned(),
        turn_id: "turn".to_owned(),
        fencing_token: 9,
    };
    let said = detail();
    let report = fleet.report(&said);
    assert_eq!(report.outcome, Outcome::FleetError);
    assert_eq!(report.failure_reason, Some(FailureClass::FrameTooLarge));
    assert!(report.failure_detail.starts_with("[UZ-RUN-032] "), "{said}");
    assert_eq!((report.fencing_token, report.tokens), (9, 0));
    assert_eq!(report.checkpoint.last_turn_id, "turn");
    assert_eq!(report.requests.0.len(), 0);
}

/// A frame too large for any retry settles its run; a frame that never
/// reached the writer, which another pass can send, releases it.
#[test]
fn a_permanent_fault_settles_and_a_transient_one_releases() {
    assert_eq!(Cause::TooLarge.remedy(), Remedy::Settle);
    assert_eq!(Cause::Undelivered.remedy(), Remedy::Release);
}

/// Only a release that actually freed the active run decrements the runner's
/// active-run gauge; a no-op release leaves the count untouched.
#[test]
fn unsent_release_metric_decrements_only_when_released() {
    let metrics = af_observability::test_util::Capture::install();
    let runner_id = "0190d5c2-7e1a-7000-8000-00000000f009";
    af_observability::producers::fleet::runner::runs(
        runner_id,
        af_observability::metrics::label::fleet::RunnerRun::Acquired,
        1,
    );
    af_observability::producers::fleet::runner::run_taken(runner_id);
    let label = [("runner_id", runner_id)];

    record_unsent_release(runner_id, false);
    assert_eq!(
        metrics.gauge("agentsfleet_runner_active_runs", &label),
        Some(1)
    );

    record_unsent_release(runner_id, true);
    assert_eq!(
        metrics.gauge("agentsfleet_runner_active_runs", &label),
        Some(0)
    );
}
