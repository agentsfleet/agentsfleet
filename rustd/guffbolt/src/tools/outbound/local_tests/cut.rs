//! A body cut at the hook's limit is still text: the cut never leaves part
//! of a character behind, and hides nothing else that is wrong with it.

use serde_json::json;

use super::super::whole_characters;
use super::*;
use crate::tools::web::WebFetch;
use crate::tools::{Context, Typed};
use crate::{CallRef, Tool as _};

/// A three-byte character: the limit is no multiple of three, so a body of
/// these is cut inside one.
const WIDE: &str = "\u{20ac}";

#[tokio::test]
async fn a_long_page_of_wide_characters_is_cut_after_a_whole_one_and_read_as_text() {
    let body = WIDE.repeat(RESPONSE_MAX_BYTES / WIDE.len() + 1);
    let page = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (address, root, _seen) = fake(&[("/wide", page.as_str())]).await;
    let outbound = LocalOutbound::routed(Arc::new(FixedLookup::default()), PUBLIC, address, root);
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

    let answered = sent(&outbound, "https://public.test/wide")
        .await
        .expect("the server answers");
    let fetched = Typed::new(WebFetch::new(&outbound))
        .call(&json!({"url": "https://public.test/wide"}), context)
        .await;

    assert!(answered.truncated, "the body ran past the limit");
    assert!(!answered.lossy, "nothing in the page was replaced");
    let whole = RESPONSE_MAX_BYTES / WIDE.len();
    assert_eq!(answered.body, WIDE.repeat(whole));
    let shown: String = fetched.text.chars().take(80).collect();
    assert_eq!(fetched.error_code, None, "{shown}");
    assert!(fetched.text.starts_with(WIDE), "{shown}");
}

/// Only a last character the cut split is dropped. A body with a bad byte
/// inside is no text, and is kept whole so it is still marked as none.
#[test]
fn a_cut_drops_a_split_last_character_and_nothing_else() {
    for (body, kept) in [
        (&b"ab"[..], 2),
        (b"ab\xe2\x82", 2),
        (b"a\xffb\xe2\x82", 5),
        (b"\xff", 1),
        (b"", 0),
    ] {
        assert_eq!(whole_characters(body), kept, "{body:?}");
    }
}
