//! A run's timers, read a page at a time.

use http::{Method, StatusCode};
use serde_json::Value;

use crate::harness::{json_body, send};

/// The timers one page names.
pub(super) fn timer_ids(page: &Value) -> Vec<Value> {
    let items = page.get("items").and_then(Value::as_array);
    items
        .into_iter()
        .flatten()
        .filter_map(|timer| timer.get("timer_id").cloned())
        .collect()
}

/// `list`, read a timer at a time, names the timers `whole` does, and no page
/// follows the last.
pub(super) async fn assert_pages_read_the_same(
    router: &axum::Router,
    list: &str,
    token: &str,
    whole: &Value,
) {
    let every = timer_ids(whole);
    let mut walked = Vec::new();
    let mut after = String::new();
    for _page in &every {
        let path = format!("{list}&limit=1{after}");
        let page = json_body(send(router, Method::GET, &path, Some(token), "").await).await;
        walked.extend(timer_ids(&page));
        let cursor = page.get("next_cursor").and_then(Value::as_str);
        after = cursor.map_or_default(|cursor| format!("&starting_after={cursor}"));
    }
    assert_eq!(walked, every);
    assert_eq!(after, "", "the last page names no cursor");
    let foreign = format!("{list}&starting_after=page-2");
    let refused = send(router, Method::GET, &foreign, Some(token), "").await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
}
