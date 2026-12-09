//! Per-call read-only classification and bounded parallel execution for
//! contiguous read-only tool calls within a single model step.

use futures_util::stream::{self, StreamExt as _};
use guffbolt_ai::{Call, Message};
use serde_json::Value;

use super::call::{Lent, Place, run};
use crate::conversation::Conversation;
use crate::tool::ToolOutput;
use crate::transcript::CallRef;

/// Maximum number of contiguous read-only calls run concurrently, matching the
/// guest vsock concurrency limit.
pub const MAX_PARALLEL_READ_CALLS: usize = 8;

/// True when `call` is side-effect-free and safe to execute concurrently with
/// adjacent read-only calls in the same step.
///
/// `manage_process` is classified per call by its `action` argument: `list` and
/// `status` are read-only parallel-safe, while `send_input` and `kill` remain
/// strictly serial.
#[must_use]
pub fn is_read_only_parallel(call: &Call) -> bool {
    match call.name.as_str() {
        "file_read" | "find" | "ls" | "grep" | "web_search" => true,
        "manage_process" => matches!(
            call.arguments.get("action").and_then(Value::as_str),
            Some("list" | "status")
        ),
        _ => false,
    }
}

async fn run_one<'a, C: Conversation + ?Sized>(
    conversation: &'a C,
    index: u64,
    call: &'a Call,
    at: Place<'a>,
    history: &'a [Message],
) -> Option<ToolOutput> {
    let call_ref = CallRef {
        step: at.step,
        index,
        call_id: call.id.clone(),
    };
    let lent = Lent {
        call_ref: &call_ref,
        mark: at.mark,
        me: at.me,
        history,
    };
    run(conversation, call, lent, false).await
}

/// Runs a contiguous slice of read-only calls concurrently up to
/// [`MAX_PARALLEL_READ_CALLS`], returning completed outputs in exact input
/// index order. Returns `(outputs, stopped)` where `stopped` is `true` when
/// cancellation aborted the batch.
pub(super) async fn run_read_only_batch<C: Conversation + ?Sized>(
    conversation: &C,
    batch: &[Call],
    first_index: u64,
    at: Place<'_>,
    history: &[Message],
) -> (Vec<ToolOutput>, bool) {
    let stop = conversation.stop();
    let mut futs = Vec::with_capacity(batch.len());
    for (index, call) in (first_index..).zip(batch) {
        futs.push(run_one(conversation, index, call, at, history));
    }
    let mut stream = stream::iter(futs).buffered(MAX_PARALLEL_READ_CALLS);

    let mut completed = Vec::with_capacity(batch.len());
    let mut stopped = false;
    loop {
        let next = tokio::select! {
            biased;
            () = stop.cancelled() => {
                stopped = true;
                break;
            }
            item = stream.next() => item,
        };
        let Some(output) = next else {
            break;
        };
        let Some(output) = output else {
            stopped = true;
            break;
        };
        completed.push(output);
    }
    drop(stream);
    (completed, stopped)
}
