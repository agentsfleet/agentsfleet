#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use af_core::test_util::trace::Capture;

use crate::client::{Call, Verb};
use crate::error;
use crate::test_support::{
    Answer, Behaviour, FLEET_ID, FakeAgent, FakeEngine, OUTCOME, PROCESSED, RUN_ID, Rig, daemon,
    payload, position, reported,
};

/// The report field the trace rides in, and the list inside it and a post.
const TRACE_FIELD: &str = "tool_calls";
const CALLS: &str = "calls";

fn rig(special: fn(&Call) -> Option<Answer>) -> Rig {
    Rig::new(
        daemon(special),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Calls),
    )
}

#[tokio::test(start_paused = true)]
async fn test_records_post_before_report() {
    let mut rig = rig(|_| None);

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let calls = rig.calls();
    let records = position(&calls, Verb::Items).unwrap();
    assert!(
        records < position(&calls, Verb::Report).unwrap(),
        "and before the report"
    );
    assert!(calls[records].path.ends_with(&format!("/{RUN_ID}/items")));
    let posted: serde_json::Value =
        serde_json::from_slice(calls[records].body.as_ref().unwrap()).unwrap();
    assert_eq!(posted["fencing_token"], 504);
    assert_eq!(posted[CALLS].as_array().unwrap().len(), 3);
    let report = reported(&calls);
    assert_eq!(report[OUTCOME], PROCESSED);
    assert_eq!(report[TRACE_FIELD][CALLS].as_array().unwrap().len(), 3);
    assert_eq!(report[TRACE_FIELD][CALLS][0]["call_id"], "1");
}

#[tokio::test(start_paused = true)]
async fn a_failed_records_post_leaves_the_report_untouched() {
    let capture = Capture::install();
    let mut rig = rig(|call| {
        (call.verb == Verb::Items).then(|| Answer::Fail(error::refused(Verb::Items, 409, None)))
    });

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let calls = rig.calls();
    let report = reported(&calls);
    assert_eq!(report[OUTCOME], PROCESSED);
    assert_eq!(
        report[TRACE_FIELD][CALLS].as_array().unwrap().len(),
        3,
        "the trace still rides"
    );
    assert_eq!(
        report["memory"][0]["key"], "k",
        "memory stays with the report"
    );
    let failed = capture.only("tool_records_post_failed");
    assert_eq!(failed.level, tracing::Level::WARN);
    assert_eq!(failed.field("run_id"), Some(RUN_ID));
}

#[tokio::test(start_paused = true)]
async fn a_run_with_no_calls_posts_no_records_and_no_trace() {
    let mut rig = Rig::new(
        daemon(|_| None),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    );

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let calls = rig.calls();
    assert_eq!(position(&calls, Verb::Items), None);
    assert!(reported(&calls).get(TRACE_FIELD).is_none());
}

#[tokio::test(start_paused = true)]
async fn generated_file_uses_only_the_producing_call_and_preserves_reply_on_refusal() {
    let mut rig = Rig::new(
        daemon(|call| {
            (call.verb == Verb::Artifacts)
                .then(|| Answer::Fail(error::refused(Verb::Artifacts, 409, None)))
        }),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Delivery),
    );
    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    let calls = rig.calls();
    let report = position(&calls, Verb::Report).unwrap();
    let mut slots = Vec::new();
    for (i, call) in calls
        .iter()
        .enumerate()
        .filter(|(_, call)| call.verb == Verb::Artifacts)
    {
        assert!(i < report);
        let body: af_wire::artifact::Publish =
            serde_json::from_slice(call.body.as_ref().unwrap()).unwrap();
        assert_eq!(
            format!("{body:?}"),
            format!("Publish {{ slot: {}, .. }}", body.slot)
        );
        assert_eq!(body.call_number, body.slot + 1);
        assert_eq!(
            body.reference,
            format!("/workspace/report-{}.csv", body.call_number)
        );
        assert_eq!(body.data, "aGVsbG8=");
        assert_eq!(body.fencing_token, 504);
        assert_eq!(body.sha256, af_core::etag::sha256_hex(b"hello"));
        slots.push(body.slot);
    }
    slots.sort_unstable();
    assert_eq!(slots, (0..12).collect::<Vec<_>>());
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
}

#[tokio::test(start_paused = true)]
async fn generated_file_success_publishes_only_verified_files() {
    let mut rig = Rig::new(
        daemon(|call| (call.verb == Verb::Artifacts).then(|| Answer::Reply(bytes::Bytes::new()))),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Delivery),
    );
    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    let calls = rig.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.verb == Verb::Artifacts)
            .count(),
        12
    );
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
}

#[tokio::test(start_paused = true)]
async fn generated_file_retries_the_same_bytes_while_other_files_finish() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let attempts = AtomicUsize::new(0);
    let mut rig = Rig::new(
        daemon(move |call| {
            if call.verb != Verb::Artifacts {
                return None;
            }
            let input: af_wire::artifact::Publish =
                serde_json::from_slice(call.body.as_ref().unwrap()).unwrap();
            if input.slot == 0 && attempts.fetch_add(1, Ordering::SeqCst) < 2 {
                return Some(Answer::Fail(error::unavailable(Verb::Artifacts, 503)));
            }
            Some(Answer::Reply(bytes::Bytes::new()))
        }),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Delivery),
    );
    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    let calls = rig.calls();
    let mut sent = calls.iter().filter(|call| call.verb == Verb::Artifacts);
    let first = sent.next().unwrap();
    let next = sent.next().unwrap();
    assert_ne!(first.body, next.body);
    assert_eq!(sent.filter(|call| call.body == first.body).count(), 2);
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
}
