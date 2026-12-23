//! Per-call read-only classification and bounded parallel execution for
//! contiguous read-only tool calls within a single model step.

use std::collections::VecDeque;

use futures_util::stream::{self, StreamExt as _};
use guffbolt_ai::{Call, Message};
use serde_json::Value;

use super::call::{Lent, Place, run};
use crate::conversation::Conversation;
use crate::tool::ToolOutput;
use crate::transcript::CallRef;

/// The most read-only calls of one step that run at once.
///
/// It keeps one step from opening a request for every call a model writes. No
/// provider or transport forces eight: it is the width the owner set (Indy,
/// Dec 23, 2026).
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
    let lent = Lent::to(&call_ref, at, history);
    run(conversation, call, lent, false).await
}

/// Runs a contiguous slice of read-only calls, at most
/// [`MAX_PARALLEL_READ_CALLS`] at once, holding each output in `held` at its
/// call's place, and answers whether the loop's stop cut the batch short.
///
/// A waiting call starts the moment any running one ends, whichever it is, so
/// a slow call holds its own place and never the calls behind it. The caller
/// holds the outputs, so what answered outlives this future when a budget
/// drops it. A call that started and did not finish is dropped here, which
/// ends it interrupted and leaves its place empty.
pub(super) async fn run_read_only_batch<C: Conversation + ?Sized>(
    conversation: &C,
    batch: &[Call],
    first_index: u64,
    at: Place<'_>,
    history: &[Message],
    held: &mut VecDeque<Option<ToolOutput>>,
) -> bool {
    let stop = conversation.stop();
    let mut calls = Vec::with_capacity(batch.len());
    for (place, (index, call)) in (first_index..).zip(batch).enumerate() {
        calls.push(async move { (place, run_one(conversation, index, call, at, history).await) });
    }
    let mut finished = stream::iter(calls).buffer_unordered(MAX_PARALLEL_READ_CALLS);
    loop {
        let next = tokio::select! {
            biased;
            () = stop.cancelled() => return true,
            next = finished.next() => next,
        };
        match next {
            None => return false,
            Some((_place, None)) => return true,
            Some((place, output)) => {
                if let Some(kept) = held.get_mut(place) {
                    *kept = output;
                }
            }
        }
    }
}
