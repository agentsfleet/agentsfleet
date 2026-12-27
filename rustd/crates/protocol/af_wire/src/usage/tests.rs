#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use super::{LineKind, RequestUsage, UsageLine};

const AT: &str = "2026-10-19T10:00:00.123Z";
const PROMPT: u32 = 1_000;
const CACHED: u32 = 200;
const WRITE: u32 = 30;
const WRITE_5M: u32 = 40;
const WRITE_1H: u32 = 50;

fn line(seq: u32) -> UsageLine {
    UsageLine {
        kind: LineKind::Model,
        seq,
        at: crate::instant::parse(AT).expect("the fixture instant parses"),
        input_tokens: PROMPT,
        cached_input_tokens: CACHED,
        cache_write_tokens: WRITE,
        cache_write_5m_tokens: WRITE_5M,
        cache_write_1h_tokens: WRITE_1H,
        output_tokens: 7,
        runtime_ms: 1_500,
    }
}

#[test]
fn the_whole_prompt_counts_cache_reads_and_every_cache_write() {
    let expected = u64::from(PROMPT + CACHED + WRITE + WRITE_5M + WRITE_1H);
    assert_eq!(line(0).whole_prompt(), expected);
}

fn request(seq: u32) -> RequestUsage {
    let full = line(seq);
    RequestUsage {
        seq,
        at: full.at,
        input_tokens: full.input_tokens,
        cached_input_tokens: full.cached_input_tokens,
        cache_write_tokens: full.cache_write_tokens,
        cache_write_5m_tokens: full.cache_write_5m_tokens,
        cache_write_1h_tokens: full.cache_write_1h_tokens,
        output_tokens: full.output_tokens,
    }
}

#[test]
fn a_request_is_a_model_line_and_a_runtime_line_carries_no_tokens() {
    let request_line = request(4).line();
    assert_eq!(request_line.kind, LineKind::Model);
    assert_eq!(request_line.runtime_ms, 0);
    assert_eq!(request_line.whole_prompt(), line(4).whole_prompt());
    let runtime = UsageLine::runtime(0, line(0).at, 2_000);
    assert_eq!(runtime.kind, LineKind::Runtime);
    assert_eq!((runtime.whole_prompt(), runtime.output_tokens), (0, 0));
    assert_eq!(runtime.runtime_ms, 2_000);
}

/// Every token count publishes the whole `u32` range, so a generated client
/// does not type a count above `i32::MAX` out of existence.
#[cfg(feature = "openapi")]
#[test]
fn the_published_token_counts_span_u32() {
    let schema = serde_json::to_value(<RequestUsage as utoipa::PartialSchema>::schema())
        .expect("the schema serializes");
    for field in [
        "input_tokens",
        "cached_input_tokens",
        "cache_write_tokens",
        "cache_write_5m_tokens",
        "cache_write_1h_tokens",
        "output_tokens",
    ] {
        let read = |key: &str| schema.pointer(&format!("/properties/{field}/{key}"));
        assert_eq!(
            read("format").and_then(serde_json::Value::as_str),
            Some("int64"),
            "{field}"
        );
        assert_eq!(
            read("minimum").and_then(serde_json::Value::as_u64),
            Some(0),
            "{field}"
        );
        assert_eq!(
            read("maximum").and_then(serde_json::Value::as_u64),
            Some(u64::from(u32::MAX)),
            "{field}"
        );
    }
}
