//! How a call ended, the output edges a frame and the trace show, and the run's
//! trace under the bounds `af_wire::tool_trace` declares.
//!
//! The daemon re-checks every bound and drops a trace that breaks one, so the
//! runner builds rows that cannot: each row's arguments and edges are cut to
//! their own bounds. No count or size caps the trace itself; every call is
//! listed, and the report's frame bounds the whole.
//!
//! Everything here takes [`Clean`] text, so the scrub has already masked every
//! secret and NUL before a bound is applied.

use std::borrow::Cow;
use std::time::Duration;

use af_wire::tool_trace::{
    ARGS_LEAF_MAX_BYTES, ARGS_MAX_BYTES, CUT_MARK, FileChange, OUTPUT_EDGE_MAX_BYTES,
    OUTPUT_EDGE_MAX_LINES, ToolCallStatus, ToolTrace, ToolTraceCall, WebSource, encoded_len,
};
use serde_json::{Map, Value};

use af_secrets::{Clean, json};

/// How one call ended, as its completion frame and its trace row carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) status: ToolCallStatus,
    pub(crate) head: Option<String>,
    pub(crate) tail: Option<String>,
    pub(crate) line_count: Option<u64>,
    pub(crate) exit_code: Option<i32>,
    pub(crate) elapsed: Duration,
    /// For an edit that succeeded, each file it changed; empty otherwise.
    pub(crate) changes: Vec<FileChange<'static>>,
    pub(crate) sources: Vec<WebSource>,
}

impl Outcome {
    /// A call that returned `output`.
    pub(crate) fn ended(
        status: ToolCallStatus,
        output: &Clean<String>,
        exit_code: Option<i32>,
        elapsed: Duration,
    ) -> Self {
        let head = edge_head(output);
        let tail = (head.len() < output.len()).then(|| edge_tail(output));
        Self {
            status,
            head: (!head.is_empty()).then_some(head),
            tail: tail.filter(|tail| !tail.is_empty()),
            line_count: Some(u64::try_from(output.lines().count()).unwrap_or(u64::MAX)),
            exit_code,
            elapsed,
            sources: Vec::new(),
            changes: Vec::new(),
        }
    }

    /// A call the run ended before it did.
    pub(crate) const fn interrupted(elapsed: Duration) -> Self {
        Self {
            status: ToolCallStatus::Interrupted,
            head: None,
            tail: None,
            line_count: None,
            exit_code: None,
            elapsed,
            sources: Vec::new(),
            changes: Vec::new(),
        }
    }
}

/// The output's first lines, within both edge bounds.
fn edge_head(output: &str) -> String {
    let lines_end = output
        .split_inclusive('\n')
        .take(OUTPUT_EDGE_MAX_LINES)
        .map(str::len)
        .sum::<usize>();
    let head = output.get(..lines_end).unwrap_or_default();
    cut_after(head, OUTPUT_EDGE_MAX_BYTES).unwrap_or_else(|| head.to_owned())
}

/// The output's last lines, within both edge bounds.
fn edge_tail(output: &str) -> String {
    let body = output.strip_suffix('\n').unwrap_or(output);
    let start = body
        .rmatch_indices('\n')
        .nth(OUTPUT_EDGE_MAX_LINES - 1)
        .map_or(0, |(newline, _)| newline + 1);
    let tail = output.get(start..).unwrap_or_default();
    if tail.len() <= OUTPUT_EDGE_MAX_BYTES {
        return tail.to_owned();
    }
    let cut = tail.len() - (OUTPUT_EDGE_MAX_BYTES - CUT_MARK.len());
    let kept = tail.get(tail.ceil_char_boundary(cut)..).unwrap_or_default();
    [CUT_MARK, kept].concat()
}

/// The start of `text` on a character boundary and the mark after it, both
/// within `most` bytes; none when `text` fits whole.
fn cut_after(text: &str, most: usize) -> Option<String> {
    (text.len() > most).then(|| {
        let cut = text.floor_char_boundary(most - CUT_MARK.len());
        [text.get(..cut).unwrap_or_default(), CUT_MARK].concat()
    })
}

/// `arguments` as a trace row and a start frame may carry them: every key and
/// string cut to its leaf bound, and the whole emptied when it still encodes
/// past `ARGS_MAX_BYTES`. Arguments that are not an object carry nothing.
pub(crate) fn bounded_arguments(arguments: &Clean<Value>) -> Map<String, Value> {
    let Value::Object(fields) = &**arguments else {
        return Map::new();
    };
    let mut bounded = Value::Object(fields.clone());
    json::rewrite(&mut bounded, &|text| cut_after(text, ARGS_LEAF_MAX_BYTES));
    match bounded {
        Value::Object(bounded) if encoded_len(&bounded) <= ARGS_MAX_BYTES => bounded,
        Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Array(_)
        | Value::Object(_) => Map::new(),
    }
}

/// The run's trace as it grows.
#[derive(Debug, Default)]
pub(crate) struct Trace {
    calls: Vec<ToolTraceCall<'static>>,
    /// Started on the first citation so other runs pay no serialization cost.
    row_bytes: Option<usize>,
}

impl Trace {
    /// Adds call `number`'s row.
    pub(crate) fn push(
        &mut self,
        number: u64,
        name: &str,
        arguments: Map<String, Value>,
        outcome: Outcome,
    ) {
        let row = ToolTraceCall {
            call_id: Cow::Owned(number.to_string()),
            name: Cow::Owned(name.to_owned()),
            arguments,
            status: outcome.status,
            recovered: false,
            output_head: outcome.head.map(Cow::Owned),
            output_tail: outcome.tail.map(Cow::Owned),
            output_line_count: outcome.line_count,
            exit_code: outcome.exit_code,
            duration_ms: af_core::clock::saturating_millis(outcome.elapsed),
            sources: outcome.sources,
            changes: outcome.changes,
        };
        if let Some(bytes) = &mut self.row_bytes {
            *bytes = bytes.saturating_add(encoded_len(&row));
        }
        self.calls.push(row);
    }

    /// Remaining space for citations on the newest call, including all previous rows.
    pub(crate) fn source_room(&mut self) -> usize {
        let prefix = br#"{"calls":[]}"#.len() + self.calls.len().saturating_sub(1);
        let bytes = self
            .row_bytes
            .get_or_insert_with(|| self.calls.iter().map(encoded_len).sum());
        af_wire::protocol::MESSAGE_BYTES_MAX.saturating_sub(prefix.saturating_add(*bytes))
    }

    /// Install the very same prefix that the full item and the live frame carry.
    pub(crate) fn cite_last(&mut self, sources: &[WebSource]) {
        if let Some(row) = self.calls.last_mut() {
            row.sources = sources.to_vec();
            if let Some(bytes) = &mut self.row_bytes {
                *bytes += br#","sources":"#.len() + encoded_len(&row.sources);
            }
        }
    }

    /// The finished trace, including a known empty set when no tool ran.
    pub(crate) fn finish(self) -> ToolTrace<'static> {
        ToolTrace {
            calls: self.calls,
            sources_in_items: false,
        }
    }
}

#[cfg(test)]
mod tests;
