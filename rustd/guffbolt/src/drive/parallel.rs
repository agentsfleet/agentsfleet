//! Per-call read-only classification and bounded parallel execution for
//! contiguous read-only tool calls within a single model step.

use futures_util::stream::{self, StreamExt as _};
use guffbolt_ai::{Call, Message};
use serde_json::Value;

use super::call::{Lent, Place, run};
use crate::conversation::Conversation;
use crate::tool::ToolOutput;
use crate::transcript::CallRef;

/// The most read-only calls of one step that run at once. Each holds its output
/// until the batch ends, so this bounds how many requests one step has open.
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

/// Runs a contiguous slice of read-only calls, at most
/// [`MAX_PARALLEL_READ_CALLS`] at once, and answers `(outputs, stopped)`: the
/// outputs in the order the model asked, and `stopped` when the loop's stop
/// cut the batch short.
///
/// A waiting call starts the moment any running one ends, whichever it is, so
/// a slow call holds its own place and never the calls behind it. Each output
/// is kept at its call's place until the batch ends.
///
/// A stopped batch answers the outputs before its first unfinished call and
/// no other. The caller pairs outputs with calls by position, so an output
/// past a gap would be read as an earlier call's. A call that started and did
/// not finish is dropped here, which ends it interrupted.
pub(super) async fn run_read_only_batch<C: Conversation + ?Sized>(
    conversation: &C,
    batch: &[Call],
    first_index: u64,
    at: Place<'_>,
    history: &[Message],
) -> (Vec<ToolOutput>, bool) {
    let stop = conversation.stop();
    let mut calls = Vec::with_capacity(batch.len());
    for (place, (index, call)) in (first_index..).zip(batch).enumerate() {
        calls.push(async move { (place, run_one(conversation, index, call, at, history).await) });
    }
    let mut finished = stream::iter(calls).buffer_unordered(MAX_PARALLEL_READ_CALLS);

    let mut outputs: Vec<Option<ToolOutput>> = batch.iter().map(|_| None).collect();
    let mut stopped = false;
    loop {
        let next = tokio::select! {
            biased;
            () = stop.cancelled() => {
                stopped = true;
                break;
            }
            next = finished.next() => next,
        };
        let Some((place, output)) = next else {
            break;
        };
        let Some(output) = output else {
            stopped = true;
            break;
        };
        if let Some(kept) = outputs.get_mut(place) {
            *kept = Some(output);
        }
    }
    drop(finished);
    let answered = outputs.into_iter().map_while(|output| output).collect();
    (answered, stopped)
}
