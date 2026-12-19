//! The `custom` rules a trace is declared with.
//!
//! Each rule reports the spelling of the [`TraceRejection`] it is, so a garde
//! report maps back to the reason a drop logs (`TraceRejection::of`).

use serde_json::{Map, Value};

use super::{
    ARGS_LEAF_MAX_BYTES, ARGS_MAX_BYTES, ToolTraceCall, TraceRejection, changes_free_of_nul,
    edge_fits, fields_free_of_nul, free_of_nul,
};

/// The smallest call number: calls count from 1.
const FIRST_CALL: i64 = 1;

/// `Ok` when `holds`, otherwise a report naming `rejection`.
fn refuse_unless(holds: bool, rejection: TraceRejection) -> garde::Result {
    if holds {
        Ok(())
    } else {
        Err(garde::Error::new(rejection.as_str()))
    }
}

/// Every string one call carries, arguments included, free of NUL.
pub(super) fn valid_call<C: ?Sized>(call: &ToolTraceCall<'_>, _context: &C) -> garde::Result {
    let edges = [call.output_head.as_deref(), call.output_tail.as_deref()];
    let clean = free_of_nul(&call.call_id)
        && free_of_nul(&call.name)
        && edges.into_iter().flatten().all(free_of_nul)
        && fields_free_of_nul(&call.arguments)
        && changes_free_of_nul(&call.changes);
    refuse_unless(clean, TraceRejection::HoldsNul)?;
    disclosed_sources(call)
}

fn disclosed_sources(call: &ToolTraceCall<'_>) -> garde::Result {
    refuse_unless(
        super::source_scope(
            &call.name,
            call.status == super::ToolCallStatus::Succeeded,
            &call.sources,
        ) && super::requested_source(&call.name, &call.arguments, &call.sources, true),
        TraceRejection::Malformed,
    )
}

/// A call id is a call number the record verb keys by: decimal digits naming
/// 1 to `i64::MAX`.
///
/// The trace's id is what "show all" resolves, as `{fence}:{call_id}`, so an
/// id the read cannot parse would be a call whose full output can never be
/// opened. Leading zeros parse, so `0…01` names call 1 at any length.
pub(super) fn call_number<C: ?Sized>(call_id: &str, context: &C) -> garde::Result {
    let numbered = af_validate::ascii_digits(call_id, context).is_ok()
        && call_id
            .parse::<i64>()
            .is_ok_and(|number| number >= FIRST_CALL);
    refuse_unless(numbered, TraceRejection::CallIdUnusable)
}

/// The arguments object, encoded, within [`ARGS_MAX_BYTES`].
pub(super) fn arguments_fit<C: ?Sized>(
    arguments: &Map<String, Value>,
    _context: &C,
) -> garde::Result {
    refuse_unless(
        af_validate::serialized_within(arguments, ARGS_MAX_BYTES),
        TraceRejection::ArgumentsTooLarge,
    )
}

/// Every key and string inside the arguments within [`ARGS_LEAF_MAX_BYTES`].
pub(super) fn argument_leaves_fit<C: ?Sized>(
    arguments: &Map<String, Value>,
    _context: &C,
) -> garde::Result {
    refuse_unless(fields_fit(arguments), TraceRejection::ArgumentTooLong)
}

/// One output edge within its byte and line bounds.
pub(super) fn edge<C: ?Sized>(edge: &str, _context: &C) -> garde::Result {
    refuse_unless(edge_fits(edge), TraceRejection::EdgeTooLarge)
}

/// Whether every key and string inside `fields` is within
/// [`ARGS_LEAF_MAX_BYTES`].
fn fields_fit(fields: &Map<String, Value>) -> bool {
    fields
        .iter()
        .all(|(key, value)| key.len() <= ARGS_LEAF_MAX_BYTES && leaves_fit(value))
}

/// Whether every key and string inside `value` is within
/// [`ARGS_LEAF_MAX_BYTES`].
///
/// Recursion is bounded by the parser, which refuses documents nested past its
/// own depth limit before a value reaches here.
fn leaves_fit(value: &Value) -> bool {
    match value {
        Value::String(text) => text.len() <= ARGS_LEAF_MAX_BYTES,
        Value::Array(items) => items.iter().all(leaves_fit),
        Value::Object(fields) => fields_fit(fields),
        Value::Null | Value::Bool(_) | Value::Number(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::call_number;

    /// Call 1, zero-padded to `bytes`.
    fn padded(bytes: usize) -> String {
        format!("{}1", "0".repeat(bytes - 1))
    }

    /// Leading zeros parse, so call 1 spelled at any width is a call id.
    #[test]
    fn a_zero_padded_call_id_names_its_call_at_any_width() {
        assert_eq!(call_number(&padded(1), &()), Ok(()));
        assert_eq!(call_number(&padded(4096), &()), Ok(()));
    }
}
