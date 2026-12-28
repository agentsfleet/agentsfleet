//! Reactive `EventWait` and bounded parallel read-only tool execution tests.

#[cfg(unix)]
mod event_wait;
mod refill;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use guffbolt::{
    Call, CallRef, Conversation, DriveState, Ending, Input, Message, Plain, Request, ToolFuture,
    ToolOutput, ToolSpec, Transcript, Unobserved, Window, drive, is_read_only_parallel,
};
use serde_json::json;
use tokio::sync::Barrier;
use tokio_util::sync::CancellationToken;

use crate::script::{Failure, Play, Script};

const READ_A: &str = "file_read";
const READ_B: &str = "manage_process";
const WRITE_A: &str = "file_write";

fn transcript_with(prompt: &str) -> Transcript {
    let mut t = Transcript::default();
    t.push(Message::user(prompt));
    t
}

struct ParallelConv<'a> {
    model: &'a Script,
    transcript: Transcript,
    stop: CancellationToken,
    read_barrier: Option<Arc<Barrier>>,
    write_active: Arc<AtomicUsize>,
    write_peak: Arc<AtomicUsize>,
    write_order: Arc<Mutex<Vec<String>>>,
    cancel_on_reads: Option<Arc<Barrier>>,
}

impl Conversation for ParallelConv<'_> {
    type Failure = Failure;
    type Model = Script;
    type Observer = Unobserved;

    fn transcript(&mut self) -> &mut Transcript {
        &mut self.transcript
    }
    fn take_input(&mut self) -> impl Future<Output = Vec<Input>> {
        std::future::ready(Vec::new())
    }
    fn model(&self) -> &Script {
        self.model
    }
    fn observer(&self) -> &Unobserved {
        &Unobserved
    }
    fn offered(&self) -> Vec<ToolSpec<'_>> {
        Vec::new()
    }
    fn request<'a>(&'a self, window: &'a Window, tools: &'a [ToolSpec<'a>]) -> Request<'a> {
        Request {
            model: "script",
            instructions: "test",
            messages: &window.messages,
            tools,
            cache_key: "parallel",
            max_output_tokens: None,
            reasoning_effort: None,
            single_attempt: false,
        }
    }
    fn dispatch<'a>(&'a self, call: &'a Call, _call_ref: &'a CallRef) -> ToolFuture<'a> {
        let name = call.name.clone();
        let tag = call
            .arguments
            .get("tag")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("x")
            .to_owned();
        let delay_ms = call
            .arguments
            .get("delay_ms")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let (read_barrier, cancel_barrier) =
            (self.read_barrier.clone(), self.cancel_on_reads.clone());
        let (write_active, write_peak, write_order) = (
            Arc::clone(&self.write_active),
            Arc::clone(&self.write_peak),
            Arc::clone(&self.write_order),
        );
        let read_only = is_read_only_parallel(call);
        Box::pin(async move {
            if read_only {
                if let Some(barrier) = cancel_barrier {
                    barrier.wait().await;
                    std::future::pending::<()>().await;
                }
                if let Some(barrier) = read_barrier {
                    barrier.wait().await;
                }
                if delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                return ToolOutput::succeeded(format!("read:{name}:{tag}"));
            }
            let now = write_active.fetch_add(1, Ordering::SeqCst) + 1;
            write_peak.fetch_max(now, Ordering::SeqCst);
            write_order
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(format!("{name}:{tag}"));
            tokio::time::sleep(Duration::from_millis(15)).await;
            write_active.fetch_sub(1, Ordering::SeqCst);
            ToolOutput::succeeded(format!("write:{name}:{tag}"))
        })
    }
    fn stop(&self) -> &CancellationToken {
        &self.stop
    }
    fn silent(&self, cut: bool) -> Failure {
        Failure::Silent(cut)
    }
}

#[tokio::test]
async fn test_drive_runs_read_only_tools_parallel_ordered_and_cancels_cleanly() {
    for (name, args, expected) in [
        ("file_read", json!({"path": "a.rs"}), true),
        (
            "manage_process",
            json!({"action": "status", "process_id": 1}),
            true,
        ),
        ("manage_process", json!({"action": "list"}), true),
        (
            "manage_process",
            json!({"action": "send_input", "process_id": 1, "input": "x"}),
            false,
        ),
        (
            "manage_process",
            json!({"action": "kill", "process_id": 1}),
            false,
        ),
    ] {
        let c = Call {
            id: "1".into(),
            name: name.into(),
            arguments: args,
        };
        assert_eq!(is_read_only_parallel(&c), expected, "{name}");
    }

    let model = Script::default().plays(
        "parallel",
        [
            Play::Call(vec![
                (READ_A, json!({"tag": "first", "delay_ms": 30})),
                (
                    READ_B,
                    json!({"action": "status", "process_id": 1, "tag": "second", "delay_ms": 15}),
                ),
                (READ_A, json!({"tag": "third", "delay_ms": 0})),
                (WRITE_A, json!({"tag": "edit1"})),
                (
                    READ_B,
                    json!({"action": "send_input", "process_id": 1, "input": "y", "tag": "edit2"}),
                ),
            ]),
            Play::Say("all done"),
        ],
    );
    let mut conv = ParallelConv {
        model: &model,
        transcript: transcript_with("inspect and edit"),
        stop: CancellationToken::new(),
        read_barrier: Some(Arc::new(Barrier::new(3))),
        write_active: Arc::new(AtomicUsize::new(0)),
        write_peak: Arc::new(AtomicUsize::new(0)),
        write_order: Arc::new(Mutex::new(Vec::new())),
        cancel_on_reads: None,
    };
    let mut state = DriveState::default();
    let ending = tokio::time::timeout(
        Duration::from_secs(3),
        drive(&mut conv, &mut Plain, &mut state),
    )
    .await
    .expect("3 parallel reads clear barrier without deadlock");
    assert!(matches!(ending, Ending::Answered(ref s) if s == "all done"));
    assert_eq!(conv.write_peak.load(Ordering::SeqCst), 1);
    let outputs: Vec<&str> = conv
        .transcript
        .messages()
        .iter()
        .filter_map(|msg| match msg {
            Message::ToolResult { parts, .. } => parts.iter().find_map(guffbolt::Part::as_text),
            _ => None,
        })
        .collect();
    assert_eq!(
        outputs,
        vec![
            "read:file_read:first",
            "read:manage_process:second",
            "read:file_read:third",
            "write:file_write:edit1",
            "write:manage_process:edit2",
        ]
    );

    assert_parallel_reads_cancel_cleanly().await;
}

async fn assert_parallel_reads_cancel_cleanly() {
    let cancel_model = Script::default().plays(
        "parallel",
        [Play::Call(vec![
            (READ_A, json!({"tag": "c1"})),
            (READ_A, json!({"tag": "c2"})),
            (READ_A, json!({"tag": "c3"})),
        ])],
    );
    let stop = CancellationToken::new();
    let barrier = Arc::new(Barrier::new(4));
    let mut cancel_conv = ParallelConv {
        model: &cancel_model,
        transcript: transcript_with("cancel mid-reads"),
        stop: stop.clone(),
        read_barrier: None,
        write_active: Arc::new(AtomicUsize::new(0)),
        write_peak: Arc::new(AtomicUsize::new(0)),
        write_order: Arc::new(Mutex::new(Vec::new())),
        cancel_on_reads: Some(Arc::clone(&barrier)),
    };
    let trigger = tokio::spawn({
        let stop = stop.clone();
        async move {
            barrier.wait().await;
            stop.cancel();
        }
    });
    let mut cancel_state = DriveState::default();
    let cancel_ending = tokio::time::timeout(
        Duration::from_secs(3),
        drive(&mut cancel_conv, &mut Plain, &mut cancel_state),
    )
    .await
    .expect("cancellation aborts in-flight parallel reads immediately");
    trigger.await.expect("cancel trigger joins");
    assert!(matches!(cancel_ending, Ending::Stopped));
}
