//! The memory verbs' response shapes, pinned here because nothing else would
//! notice a renamed or reordered field — and a response body no test pins is
//! exactly the shape a handler used to spell inline with `json!`.
#![expect(
    clippy::unwrap_used,
    reason = "test target: a shape that will not serialize is an unmet precondition"
)]

use std::borrow::Cow;

use af_wire::memory::{
    CATEGORY_MAX_BYTES, INDEXED_TEXT_MAX_BYTES, MemoryDelta, MemoryRecallRequest, PINNED_CATEGORY,
    Visibility,
};
use garde::Validate as _;

/// The published recall `limit` is the range the request type proves, so a
/// client generated from the spec never sends a limit the daemon refuses: at
/// least one, and no ceiling.
#[cfg(feature = "openapi")]
#[test]
fn test_the_published_recall_limit_is_the_proved_range() {
    let schema =
        serde_json::to_value(<MemoryRecallRequest<'_> as utoipa::PartialSchema>::schema()).unwrap();
    let limit = |bound: &str| {
        schema
            .pointer(&format!("/properties/limit/{bound}"))
            .and_then(serde_json::Value::as_u64)
    };
    assert_eq!(limit("minimum"), Some(1), "{schema}");
    assert_eq!(limit("maximum"), None, "{schema}");
}

/// A recall query holding NUL is malformed, named on `query`: the search runs
/// as a Postgres parameter, where NUL fails the statement instead of matching
/// nothing, and a runner should hear "malformed", not "datastore error".
#[test]
fn test_a_recall_query_holding_nul_is_malformed() {
    let clean = MemoryRecallRequest {
        fencing_token: 1,
        query: Cow::Borrowed("deploy"),
        limit: 1,
    };
    clean.validate().unwrap();

    let report = MemoryRecallRequest {
        query: Cow::Borrowed("dep\0loy"),
        ..clean
    }
    .validate()
    .unwrap_err();

    let paths: Vec<String> = report.iter().map(|(path, _)| path.to_string()).collect();
    assert_eq!(paths, ["query"]);
}

/// A delta holding NUL in any text field is malformed, and the report names
/// that field: Postgres cannot store NUL in `text`, so one such delta would
/// fail the whole push's statement instead of being skipped as malformed.
#[test]
fn test_a_delta_holding_nul_is_malformed_on_every_text_field() {
    let clean = MemoryDelta {
        key: Cow::Borrowed("deploy_target"),
        content: Cow::Borrowed("fly in iad"),
        category: Cow::Borrowed(PINNED_CATEGORY),
        visibility: Visibility::Fleet,
    };
    clean.validate().unwrap();

    let nul = Cow::Borrowed("before\0after");
    for (field, delta) in [
        (
            "key",
            MemoryDelta {
                key: nul.clone(),
                ..clean.clone()
            },
        ),
        (
            "content",
            MemoryDelta {
                content: nul.clone(),
                ..clean.clone()
            },
        ),
        (
            "category",
            MemoryDelta {
                category: nul.clone(),
                ..clean.clone()
            },
        ),
    ] {
        let report = delta.validate().unwrap_err();
        let paths: Vec<String> = report.iter().map(|(path, _)| path.to_string()).collect();
        assert_eq!(paths, [field], "{field}");
    }
}

/// `category` sits in `idx_entries_fleet_id_category_updated_at` beside a
/// trailing `id DESC` UUID, so its ceiling is 16 bytes tighter than `key`.
#[test]
fn test_delta_category_is_bounded_by_category_max_bytes() {
    assert_eq!(CATEGORY_MAX_BYTES, INDEXED_TEXT_MAX_BYTES - 16);
    assert_eq!(CATEGORY_MAX_BYTES, 2_652);

    let at_cap = MemoryDelta {
        key: Cow::Owned("k".repeat(INDEXED_TEXT_MAX_BYTES)),
        content: Cow::Borrowed("remembered"),
        category: Cow::Owned("c".repeat(CATEGORY_MAX_BYTES)),
        visibility: Visibility::Fleet,
    };
    at_cap.validate().unwrap();

    let over_cap = MemoryDelta {
        category: Cow::Owned("c".repeat(CATEGORY_MAX_BYTES + 1)),
        ..at_cap
    };
    let report = over_cap.validate().unwrap_err();
    let paths: Vec<String> = report.iter().map(|(path, _)| path.to_string()).collect();
    assert_eq!(paths, ["category"]);
}
