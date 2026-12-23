//! Keep a report within the wire frame when its last answer or memory grew
//! after the calls emitted their live completions. The full items already
//! posted under this fence hold the identical sources for durable history.
use std::borrow::Cow;
use std::num::NonZeroU64;

use af_wire::protocol::{MESSAGE_BYTES_MAX, Up};
use af_wire::report::ReportRequest;
use af_wire::tool_trace::ToolTrace;
use zeroize::Zeroizing;

use crate::{Result, error};

fn fits(request: &ReportRequest<'_>) -> bool {
    // The request id is assigned later; its longest encoding bounds every send.
    let envelope = Up::Report {
        request_id: NonZeroU64::MAX,
        request: Box::new(Cow::Borrowed(request)),
    };
    af_validate::serialized_within(&envelope, MESSAGE_BYTES_MAX)
}

pub(crate) fn encode(request: &mut ReportRequest<'_>) -> Result<Zeroizing<Vec<u8>>> {
    let encode = |report: &ReportRequest<'_>| {
        serde_json::to_vec(report)
            .map(Zeroizing::new)
            .map_err(error::encode)
    };
    // A normal report needs at most one frame check, even with both files and sources.
    if !request.artifacts.is_empty() {
        if fits(request) {
            return encode(request);
        }
        request.artifacts.clear();
    }
    let Some(raw) = request.tool_calls else {
        return encode(request);
    };
    if fits(request) {
        return encode(request);
    }
    let Ok(mut trace) = raw.narrow() else {
        return encode(request);
    };
    if !take_sources(&mut trace) {
        return encode(request);
    }
    let packed = serde_json::to_string(&trace)
        .map(Zeroizing::new)
        .map_err(error::encode)?;
    let mut compact = request.clone();
    compact.tool_calls = Some(serde_json::from_str(&packed).map_err(error::encode)?);
    encode(&compact)
}

fn take_sources(trace: &mut ToolTrace<'_>) -> bool {
    if !trace.calls.iter().any(|call| !call.sources.is_empty()) {
        return false;
    }
    for call in &mut trace.calls {
        call.sources.clear();
    }
    trace.sources_in_items = true;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn an_oversized_report_without_citations_does_not_claim_items_can_restore_it()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let raw = crate::test_support::report_body();
        let mut report: ReportRequest<'_> = serde_json::from_slice(&raw)?;
        report.response_text = Cow::Owned("a".repeat(MESSAGE_BYTES_MAX));
        for trace in [r#"{"calls":[]}"#, r#"{"calls":"unreadable"}"#] {
            report.tool_calls = Some(serde_json::from_str(trace)?);
            report.artifacts.push(af_wire::artifact::Manifest {
                slot: 0,
                call_number: 1,
                reference: "/workspace/report.csv".into(),
                size_bytes: 0,
                sha256: af_core::etag::sha256_hex(b""),
            });
            let encoded = encode(&mut report)?;
            let preserved: ReportRequest<'_> = serde_json::from_slice(&encoded)?;
            assert!(preserved.artifacts.is_empty());
            assert_eq!(preserved.tool_calls, report.tool_calls);
            assert_eq!(preserved.response_text.len(), report.response_text.len());
        }
        Ok(())
    }

    #[test]
    fn expanded_report_cites_its_fenced_items_when_the_final_answer_fills_the_frame()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let raw = crate::test_support::report_body();
        let mut report: serde_json::Map<String, Value> = serde_json::from_slice(&raw)?;
        let source =
            json!({"url":"https://docs.example.test/","title":"a".repeat(MESSAGE_BYTES_MAX / 2)});
        report.insert(
            "tool_calls".into(),
            json!({"calls":[{
                "call_id":"1", "name":"web_search", "arguments":{}, "status":"succeeded",
                "duration_ms":1, "sources":[source]
            }]}),
        );
        report.insert(
            "response_text".into(),
            Value::String("b".repeat(MESSAGE_BYTES_MAX / 2)),
        );
        let raw = serde_json::to_vec(&report)?;
        let mut wire: ReportRequest<'_> = serde_json::from_slice(&raw)?;
        let saved = encode(&mut wire)?;
        let compact: ReportRequest<'_> = serde_json::from_slice(&saved)?;
        assert_eq!(wire.response_text, compact.response_text);
        let trace = compact
            .tool_calls
            .ok_or("missing trace")?
            .narrow()
            .map_err(af_wire::tool_trace::TraceRejection::as_str)?;
        assert!(trace.sources_in_items);
        assert!(trace.calls.iter().all(|call| call.sources.is_empty()));
        let frame = Up::Report {
            request_id: NonZeroU64::MAX,
            request: Box::new(Cow::Borrowed(&compact)),
        };
        assert!(af_validate::serialized_within(&frame, MESSAGE_BYTES_MAX));
        Ok(())
    }
}
