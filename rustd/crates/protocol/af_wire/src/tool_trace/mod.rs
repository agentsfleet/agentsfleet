//! A run's tool trace: each call it made and how that call ended, kept with
//! the run's answer so a thread reloaded later still shows what the fleet did.
//!
//! The runner builds the trace and the daemon is the authority on what is
//! stored. Both read the bounds below, declared on the types with garde, so a
//! trace the runner checks with [`ToolTrace::validate`] is one the daemon
//! accepts. The daemon checks again because it cannot trust the runner to
//! have checked.
//!
//! Arguments and output edges are scrubbed runner-side before they reach this
//! type, so resolved secret bytes never cross this boundary.

use std::borrow::Cow;

use garde::Validate;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use self::rules::{argument_leaves_fit, arguments_fit, call_number, edge, valid_call};

/// The largest arguments object one call may carry, encoded.
// limit: TL26
pub const ARGS_MAX_BYTES: usize = 2048;

/// The longest string value anywhere inside a call's arguments.
// limit: TL26
pub const ARGS_LEAF_MAX_BYTES: usize = 256;

/// What ends a cut argument and a cut output head, and starts a cut output
/// tail, inside the bound it was cut to: a reader sees there was more.
pub const CUT_MARK: &str = "…";

/// The most lines an output edge may hold.
// limit: TL26
pub const OUTPUT_EDGE_MAX_LINES: usize = 5;

/// The most bytes an output edge may hold.
// limit: TL26
pub const OUTPUT_EDGE_MAX_BYTES: usize = 1024;

/// How one tool call ended.
///
/// Every call ends exactly once. A call the run never finished, after a crash,
/// a kill or a timeout, ends `interrupted`. So no call is left running in a
/// browser or missing from the record.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    /// The tool ran and returned what it was asked for.
    Succeeded,
    /// The tool ran and reported an error, or exited non-zero.
    Failed,
    /// The run ended before the call did.
    Interrupted,
}

/// One call in a run's trace.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
// Every string the call carries, so NUL is one rule over the whole call
// rather than a second rule beside each field's own.
#[garde(custom(valid_call))]
pub struct ToolTraceCall<'a> {
    /// Call number starting at 1, as a decimal string. Other formats are dropped. The server
    /// adds `{fence}:` to match the activity stream's identifier.
    #[serde(borrow)]
    #[garde(custom(call_number))]
    pub call_id: Cow<'a, str>,
    /// Which tool.
    #[serde(borrow)]
    #[garde(skip)]
    pub name: Cow<'a, str>,
    /// The arguments the call was made with, secret values masked. At most
    /// 2048 bytes encoded, no string or key inside longer than 256 bytes, and
    /// no NUL character anywhere. A longer string or key is cut to those 256
    /// bytes and ends with `…`.
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    #[garde(custom(arguments_fit), custom(argument_leaves_fit))]
    pub arguments: Map<String, Value>,
    /// How the call ended.
    #[garde(skip)]
    pub status: ToolCallStatus,
    /// True when this call failed and a later succeeding call in the same run
    /// made the step good (or it was a read-only lookup superseded by progress).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[garde(skip)]
    pub recovered: bool,
    /// The output's first lines, at most 5 lines and 1024 bytes, ending with
    /// `…` when the bytes cut them. Absent when the call returned nothing.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(custom(edge)))]
    pub output_head: Option<Cow<'a, str>>,
    /// The output's last lines, at most 5 lines and 1024 bytes, starting with
    /// `…` when the bytes cut them. Absent when the head already holds the
    /// whole output.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(custom(edge)))]
    pub output_tail: Option<Cow<'a, str>>,
    /// How many lines the whole output had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub output_line_count: Option<u64>,
    /// The process's exit code, for a call that ran one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub exit_code: Option<i32>,
    /// How long the call took, in milliseconds.
    #[garde(skip)]
    pub duration_ms: u64,
    /// For an edit: each file it changed and the lines it added and removed.
    /// Absent for any other call, and for an edit that failed.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    #[garde(dive)]
    pub changes: Vec<FileChange<'a>>,
    /// Pages returned by this call, in their original order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[garde(dive)]
    pub sources: Vec<WebSource>,
}

/// Every call one run made, oldest first.
///
/// No count or size caps the list: the report's frame
/// (`crate::protocol::MESSAGE_BYTES_MAX`) bounds it, and each row keeps only
/// its short preview.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ToolTrace<'a> {
    /// Every call the run made.
    #[serde(borrow)]
    #[garde(dive)]
    pub calls: Vec<ToolTraceCall<'a>>,
    /// The final report needed the room taken by duplicate citations. Settlement
    /// restores them from this run's numbered items in the same transaction.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[garde(skip)]
    pub sources_in_items: bool,
}

/// Which bound a trace broke.
///
/// The spelling is what the daemon logs when it drops a trace, so an operator
/// reading the drop knows which bound to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceRejection {
    /// A call id that is not a decimal call number from 1 to `i64::MAX`, the
    /// number the call's full record is posted and read under.
    CallIdUnusable,
    /// An arguments object over [`ARGS_MAX_BYTES`] encoded.
    ArgumentsTooLarge,
    /// A string or key inside the arguments over [`ARGS_LEAF_MAX_BYTES`].
    ArgumentTooLong,
    /// An output edge over [`OUTPUT_EDGE_MAX_BYTES`] or
    /// [`OUTPUT_EDGE_MAX_LINES`].
    EdgeTooLarge,
    /// Not a trace at all: the JSON is the wrong shape.
    Malformed,
    /// A string holds a NUL character, which a stored trace cannot: Postgres
    /// `jsonb` refuses `\u0000`, and the trace is written in the statement
    /// that settles the run.
    HoldsNul,
}

impl TraceRejection {
    /// The reason as a drop log spells it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CallIdUnusable => "call_id_unusable",
            Self::ArgumentsTooLarge => "arguments_too_large",
            Self::ArgumentTooLong => "argument_too_long",
            Self::EdgeTooLarge => "edge_too_large",
            Self::Malformed => "malformed",
            Self::HoldsNul => "holds_nul",
        }
    }

    /// The rejections a rule of this module reports, in the order one wins
    /// when a trace breaks several.
    const BY_PRECEDENCE: [Self; 5] = [
        Self::HoldsNul,
        Self::CallIdUnusable,
        Self::ArgumentsTooLarge,
        Self::ArgumentTooLong,
        Self::EdgeTooLarge,
    ];

    /// The rejection a garde report names: each rule this module wrote
    /// reports its own spelling, so it is matched by message.
    fn of(report: &garde::Report) -> Self {
        Self::BY_PRECEDENCE
            .into_iter()
            .find(|rejection| {
                report
                    .iter()
                    .any(|(_path, error)| error.message() == rejection.as_str())
            })
            .unwrap_or(Self::Malformed)
    }
}

impl ToolTrace<'_> {
    /// Check every bound the type declares, the highest-precedence break
    /// answering.
    ///
    /// # Errors
    /// The [`TraceRejection`] naming the bound the trace breaks.
    pub fn validate(&self) -> Result<(), TraceRejection> {
        Validate::validate(self).map_err(|report| TraceRejection::of(&report))
    }
}

/// A trace as the runner sent it, before anything has read it.
///
/// The report carries its trace this way so that a trace of the wrong shape is
/// refused on its own, after the report's own fields have parsed: the run's
/// answer must never be lost over its tool list. [`RawToolTrace::narrow`] is
/// the one place the bytes become a [`ToolTrace`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RawToolTrace<'a>(#[serde(borrow)] &'a RawValue);

impl PartialEq for RawToolTrace<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.0.get() == other.0.get()
    }
}

impl Eq for RawToolTrace<'_> {}

impl<'a> RawToolTrace<'a> {
    /// How many bytes the runner sent.
    #[must_use]
    pub fn byte_len(self) -> usize {
        self.0.get().len()
    }

    /// The trace these bytes hold, if it is one and every row fits its
    /// bounds.
    ///
    /// # Errors
    /// The [`TraceRejection`] naming why the trace cannot be kept.
    pub fn narrow(self) -> Result<ToolTrace<'a>, TraceRejection> {
        let trace: ToolTrace<'a> =
            serde_json::from_str(self.0.get()).map_err(|_shape| TraceRejection::Malformed)?;
        trace.validate()?;
        Ok(trace)
    }
}

/// Whether one output edge is within [`OUTPUT_EDGE_MAX_BYTES`] and
/// [`OUTPUT_EDGE_MAX_LINES`].
///
/// Shared with the live `tool_call_completed` frame, whose edges are the same
/// edges the trace keeps.
#[must_use]
pub fn edge_fits(edge: &str) -> bool {
    edge.len() <= OUTPUT_EDGE_MAX_BYTES && edge.lines().count() <= OUTPUT_EDGE_MAX_LINES
}

/// How many bytes `value` encodes to as compact JSON.
///
/// Encoding maps with string keys, strings and integers cannot fail; a failure
/// would answer the largest size, which every bound refuses. Public so the
/// runner that fits a trace or a record to these bounds measures it the way
/// they are checked.
#[must_use]
pub fn encoded_len<T: Serialize>(value: &T) -> usize {
    af_validate::serialized_len(value).unwrap_or(usize::MAX)
}

mod source;
pub use source::WebSource;
pub(crate) use source::{requested_source, source_scope};

mod call_id;
mod change;
mod nul;
mod recovery;
mod rules;

pub use self::call_id::{CALL_ID_SEPARATOR, fenced_call_id, parse_fenced_call_id};
pub use self::change::{FileChange, changes_fit, changes_free_of_nul};
pub use self::nul::{fields_free_of_nul, free_of_nul};
pub use self::recovery::classify_recovered;

#[cfg(test)]
mod tests;
