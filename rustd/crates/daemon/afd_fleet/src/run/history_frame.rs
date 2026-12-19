//! Fit a run assignment payload within one transport frame ([`MESSAGE_BYTES_MAX`]).
//!
//! Drops the assignment's oldest turns first, then empties its oldest finished
//! calls' bodies, until the framed payload fits, and logs and counts any cut.

use std::borrow::Cow;

use af_observability::metrics::label::fleet::HistoryCut;
use af_observability::producers::fleet::history as metrics;
use af_wire::protocol::MESSAGE_BYTES_MAX;
use af_wire::run::RunPayload;

/// The event an assignment whose oldest turns the frame cut is logged under.
pub(super) const EVENT_HISTORY_CUT: &str = "run_history_cut_to_frame";
/// What a finished call the frame emptied answers, in place of its output.
pub(super) const CALL_CUT: &str = "[cut to fit the run frame]";
/// Room the run frame's envelope takes around its payload: the message's
/// `type` and the run's `kind` tags. Measured in this module's tests.
pub(crate) const FRAME_ENVELOPE_BYTES: usize = 64;

/// `payload` with its oldest turns dropped, then its oldest finished calls'
/// arguments and output, until the assignment fits one run frame.
///
/// The frame is a transport limit, so the cut is logged and counted. A
/// payload still past the frame is left for the gateway, which fails its run
/// as too large.
#[must_use]
pub fn fit_frame(mut payload: RunPayload<'_>) -> RunPayload<'_> {
    let room = MESSAGE_BYTES_MAX.saturating_sub(FRAME_ENVELOPE_BYTES);
    let mut dropped = 0_usize;
    while !payload.history.is_empty() {
        let Ok(total) = af_validate::serialized_len(&payload) else {
            break;
        };
        let Some(mut over) = total.checked_sub(room).filter(|over| *over > 0) else {
            break;
        };
        // Each dropped turn takes its bytes and one comma; drop as many of
        // the oldest as the excess needs, then measure again.
        let take = payload
            .history
            .iter()
            .take_while(|turn| {
                let taking = over > 0;
                over = over.saturating_sub(af_validate::serialized_len(turn).unwrap_or(0) + 1);
                taking
            })
            .count()
            .max(1);
        payload.history.drain(..take.min(payload.history.len()));
        dropped += take;
    }
    // History gone, the oldest finished calls give up their bodies in O(N) by
    // computing the excess once instead of re-serializing the full payload per call.
    let mut emptied = 0_usize;
    if let Ok(total) = af_validate::serialized_len(&payload)
        && let Some(mut over) = total.checked_sub(room).filter(|over| *over > 0)
    {
        for call in &mut payload.finished_calls {
            let before = af_validate::serialized_len(call).unwrap_or(0);
            call.output = Cow::Borrowed(CALL_CUT);
            call.arguments.clear();
            emptied += 1;
            let after = af_validate::serialized_len(call).unwrap_or(0);
            over = over.saturating_sub(before.saturating_sub(after));
            if over == 0 {
                break;
            }
        }
        // Final check in case JSON escaping differences left a few bytes over.
        while af_validate::serialized_len(&payload).is_ok_and(|cur| cur > room) {
            let Some(call) = payload.finished_calls.get_mut(emptied) else {
                break;
            };
            call.output = Cow::Borrowed(CALL_CUT);
            call.arguments.clear();
            emptied += 1;
        }
    }
    if dropped > 0 || emptied > 0 {
        metrics::cut(HistoryCut::Frame);
        let run_id = payload.run_id.as_ref();
        let kept = payload.history.len();
        let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
        let event = EVENT_HISTORY_CUT;
        tracing::warn!(error_code, run_id, dropped, kept, emptied, event);
    }
    payload
}
