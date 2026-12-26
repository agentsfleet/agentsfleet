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
    assert_eq!(position(&calls, Verb::Artifacts), None);
    let answer = reported(&calls);
    let mut slots = Vec::new();
    for value in answer["artifacts"].as_array().unwrap() {
        let body: af_wire::artifact::Manifest = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(
            format!("{body:?}"),
            format!("Manifest {{ slot: {}, .. }}", body.slot)
        );
        assert_eq!(body.call_number, body.slot + 1);
        assert_eq!(
            body.reference,
            format!("/workspace/report-{}.csv", body.call_number)
        );
        assert_eq!(body.size_bytes, 5);
        assert!(value.get("data").is_none());
        assert_eq!(body.sha256, af_core::etag::sha256_hex(b"hello"));
        slots.push(body.slot);
    }
    slots.sort_unstable();
    assert_eq!(slots, (0..12).collect::<Vec<_>>());
    // The fixture's last path is longer than an index row holds.
    let told = answer["response_text"].as_str().unwrap();
    assert!(
        told.ends_with(
            "far.csv)\n\nThe file \"far.csv\" was not delivered: its path is 3018 bytes long, and \
             at most 2668 can be kept. Give it a shorter path and ask again."
        ),
        "{told}"
    );
    assert_eq!(answer[OUTCOME], PROCESSED);
    worker::drain(&rig.lessee).await.unwrap();
    assert_eq!(
        rig.calls()
            .iter()
            .filter(|call| call.verb == Verb::Artifacts)
            .count(),
        12
    );
    worker::drain(&rig.lessee).await.unwrap();
    assert_eq!(position(&rig.calls(), Verb::Artifacts), None);
}

#[tokio::test]
async fn generated_file_unavailable_queue_keeps_the_reply_and_recovers_on_disk() {
    use std::fs;
    let mut rig = Rig::new(
        daemon(|_| None),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Delivery),
    );
    let root = worker::directory(&rig.lessee);
    fs::create_dir_all(root.parent().unwrap()).unwrap();
    fs::write(&root, []).unwrap();
    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    let calls = rig.calls();
    let answer = reported(&calls);
    assert_eq!(answer[OUTCOME], PROCESSED);
    assert!(answer["artifacts"].as_array().is_none_or(Vec::is_empty));
    assert!(worker::drain(&rig.lessee).await.is_err());

    fs::remove_file(&root).unwrap();
    fs::create_dir_all(root.join("unrelated")).unwrap();
    let old = root.join(format!("{RUN_ID}.504.0"));
    fs::File::create(&old)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    let partial = root.join("capture-in-progress");
    fs::write(&partial, []).unwrap();
    worker::drain(&rig.lessee).await.unwrap();
    assert!(!old.exists());
    assert!(partial.exists());
    assert_eq!(position(&rig.calls(), Verb::Artifacts), None);
}

use crate::run_loop::delivery::worker;
use af_wire::artifact::{Action, Progress, State, Transfer};

fn transfer(call: &Call) -> (Transfer, &[u8]) {
    let bytes = call.body.as_ref().unwrap();
    let pos = bytes.iter().position(|b| *b == b'\n').unwrap();
    let input: Transfer = serde_json::from_slice(&bytes[..pos]).unwrap();
    assert_eq!(input.fencing_token, 504);
    (input, &bytes[pos + 1..])
}

fn progress(state: State, received_bytes: u64) -> Answer {
    Answer::Reply(
        serde_json::to_vec(&Progress {
            state,
            received_bytes,
        })
        .unwrap()
        .into(),
    )
}

#[tokio::test]
async fn generated_file_stalled_bucket_never_holds_the_next_chat_and_resumes_after_restart() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let stalled = Arc::new(AtomicBool::new(true));
    let gate = Arc::clone(&stalled);
    let mut rig = Rig::new(
        daemon(move |call| {
            if call.verb != Verb::Artifacts {
                return None;
            }
            if gate.load(Ordering::SeqCst) {
                return Some(Answer::Stall);
            }
            let (input, bytes) = transfer(call);
            Some(match input.action {
                Action::Probe => progress(State::Uploading, 2),
                Action::Append(offset) => {
                    assert_eq!(offset, 2);
                    assert_eq!(bytes, b"llo");
                    progress(State::Ready, 5)
                }
                Action::Interrupt => progress(State::Interrupted, 2),
            })
        }),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Delivery),
    );
    worker::drain(&rig.lessee).await.unwrap();
    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    assert_eq!(reported(&rig.calls())[OUTCOME], PROCESSED);
    let owner = Arc::clone(&rig.lessee);
    {
        let background = worker::serve(&owner);
        tokio::pin!(background);
        tokio::select! {
            never=&mut background=>match never {},
            ()=async{
                while position(&rig.calls(),Verb::Artifacts).is_none(){tokio::task::yield_now().await;}
                let next="01953547-5555-7777-8888-222222222222";
                rig.run(&payload(next,FLEET_ID)).await.unwrap();
                assert_eq!(reported(&rig.calls())[OUTCOME],PROCESSED);
            }=>{},
        }
    }
    stalled.store(false, Ordering::SeqCst);
    worker::drain(&owner).await.unwrap();
    assert!(
        rig.calls()
            .iter()
            .filter(|c| c.verb == Verb::Artifacts)
            .count()
            >= 24
    );
    worker::drain(&owner).await.unwrap();
    assert_eq!(position(&rig.calls(), Verb::Artifacts), None);
}

#[tokio::test(start_paused = true)]
async fn generated_file_retries_the_same_bytes_while_other_files_finish() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let raced = AtomicUsize::new(0);
    let attempts = AtomicUsize::new(0);
    let mut rig = Rig::new(
        daemon(move |call| {
            if call.verb != Verb::Artifacts {
                return None;
            }
            let (input, data) = transfer(call);
            Some(match input.action {
                Action::Probe if input.slot == 1 => progress(State::Cancelled, 0),
                Action::Probe if input.slot == 2 => progress(State::Preparing, 0),
                Action::Probe if input.slot == 3 => progress(State::Expired, 0),
                Action::Probe if input.slot == 5 && raced.load(Ordering::SeqCst) != 0 => {
                    progress(State::Uploading, 2)
                }
                Action::Probe if input.slot == 6 => progress(State::Interrupted, 0),
                Action::Probe if input.slot == 7 => {
                    Answer::Fail(error::refused(Verb::Artifacts, 409, None))
                }
                Action::Append(0) if input.slot == 5 => {
                    raced.fetch_add(1, Ordering::SeqCst);
                    Answer::Fail(error::refused(Verb::Artifacts, 409, None))
                }
                Action::Append(2) if input.slot == 5 => {
                    assert_eq!(data, b"llo");
                    progress(State::Ready, 5)
                }
                Action::Append(_) if input.slot == 8 => progress(State::Uploading, 0),
                Action::Probe => progress(State::Uploading, 0),
                Action::Interrupt => progress(State::Interrupted, 0),
                Action::Append(_) => {
                    assert_eq!(data, b"hello");
                    if input.slot == 4
                        || (input.slot == 0 && attempts.fetch_add(1, Ordering::SeqCst) < 2)
                    {
                        return Some(Answer::Fail(error::unavailable(Verb::Artifacts, 503)));
                    }
                    progress(State::Ready, 5)
                }
            })
        }),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Delivery),
    );
    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    worker::drain(&rig.lessee).await.unwrap();
    let calls = rig.calls();
    let sent = calls
        .iter()
        .filter(|call| call.verb == Verb::Artifacts)
        .map(transfer)
        .collect::<Vec<_>>();
    assert_eq!(
        sent.iter()
            .filter(|(job, _)| job.slot == 0 && matches!(job.action, Action::Append(0)))
            .count(),
        3
    );
    assert!(
        sent.iter()
            .any(|(job, _)| job.slot == 4 && matches!(job.action, Action::Interrupt))
    );
    assert!(
        sent.iter()
            .any(|(job, _)| job.slot == 5 && matches!(job.action, Action::Append(2)))
    );
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
}

#[tokio::test]
async fn generated_file_sends_a_native_part_and_short_tail_from_one_snapshot() {
    use af_wire::artifact::PART_BYTES;
    let mut runner = rig(|call| {
        if call.verb != Verb::Artifacts {
            return None;
        }
        let (header, bytes) = transfer(call);
        Some(match header.action {
            Action::Probe => progress(State::Uploading, 0),
            Action::Append(0) => {
                assert_eq!(bytes.len() as u64, PART_BYTES);
                assert!(bytes.iter().all(|&byte| byte == 7));
                progress(State::Uploading, PART_BYTES)
            }
            Action::Append(PART_BYTES) => {
                assert_eq!(bytes, b"tail");
                progress(State::Ready, PART_BYTES + 4)
            }
            _ => Answer::Fail(error::refused(Verb::Artifacts, 400, None)),
        })
    });
    let root = worker::directory(&runner.lessee);
    std::fs::create_dir_all(&root).unwrap();
    let snapshot = root.join(format!("{RUN_ID}.504.0"));
    let mut data = vec![7; usize::try_from(PART_BYTES).unwrap()];
    data.extend_from_slice(b"tail");
    std::fs::write(&snapshot, data).unwrap();
    worker::drain(&runner.lessee).await.unwrap();
    assert!(!snapshot.exists());
    assert_eq!(
        runner
            .calls()
            .iter()
            .filter(|c| c.verb == Verb::Artifacts)
            .count(),
        3
    );
}

#[test]
fn generated_file_parts_fit_the_runner_frame_and_native_part_count() {
    use af_wire::artifact::{MAX_FILE_BYTES, PART_BYTES, part_bytes};
    let header = Transfer {
        slot: u64::MAX,
        fencing_token: u64::MAX,
        action: Action::Append(u64::MAX),
    };
    let prefix = serde_json::to_vec(&header).unwrap().len() + 1;
    for size in [
        0,
        1,
        PART_BYTES,
        PART_BYTES * 10_000,
        PART_BYTES * 10_000 + 1,
        MAX_FILE_BYTES,
    ] {
        let width = part_bytes(size);
        assert!(size.div_ceil(width) <= 10_000);
        assert!(usize::try_from(width).unwrap() + prefix <= af_wire::protocol::MESSAGE_BYTES_MAX);
    }
}
