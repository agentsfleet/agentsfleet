//! A body cut at the hook's limit is still text: the cut never leaves part
//! of a character behind.

use serde_json::json;

use super::*;
use crate::tools::web::WebFetch;
use crate::tools::{Context, Typed};
use crate::{CallRef, Tool as _};

/// A three-byte character: the limit is no multiple of three, so a body of
/// these is cut inside one.
const WIDE: &str = "\u{20ac}";

/// A hook reaching a fake server whose `/wide` is a plain-text page of
/// [`WIDE`] characters that runs past the limit.
async fn serving_a_wide_page() -> LocalOutbound {
    let body = WIDE.repeat(RESPONSE_MAX_BYTES / WIDE.len() + 1);
    let page = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (address, root, _seen) = fake(&[("/wide", page.as_str())]).await;
    LocalOutbound::routed(Arc::new(FixedLookup::default()), PUBLIC, address, root)
}

#[tokio::test]
async fn a_body_cut_inside_a_character_ends_at_the_last_whole_one() {
    let outbound = serving_a_wide_page().await;

    let answered = sent(&outbound, "https://public.test/wide")
        .await
        .expect("the server answers");

    assert!(answered.truncated, "the body ran past the limit");
    assert!(!answered.lossy, "nothing in the page was replaced");
    assert_eq!(
        answered.body.len(),
        RESPONSE_MAX_BYTES - RESPONSE_MAX_BYTES % WIDE.len()
    );
    assert!(
        answered
            .body
            .chars()
            .all(|character| WIDE.contains(character))
    );
}

#[tokio::test]
async fn web_fetch_reads_a_page_of_wide_characters_longer_than_the_limit_as_text() {
    let outbound = serving_a_wide_page().await;
    let call_ref = CallRef {
        step: 1,
        index: 0,
        call_id: "call-1".to_owned(),
    };
    let context = Context {
        call_ref: &call_ref,
        run_id: "run-1",
        wake: None,
    };

    let output = Typed::new(WebFetch::new(&outbound))
        .call(&json!({"url": "https://public.test/wide"}), context)
        .await;

    let shown: String = output.text.chars().take(80).collect();
    assert_eq!(output.error_code, None, "{shown}");
    assert!(output.text.starts_with(WIDE), "{shown}");
}
