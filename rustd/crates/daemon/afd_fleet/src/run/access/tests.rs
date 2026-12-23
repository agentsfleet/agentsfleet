//! Host validation for secret access-restore requests, without a datastore.
#![expect(
    clippy::expect_used,
    reason = "a refused fixture fails the proof loudly"
)]

use serde_json::json;

use super::readable_host;

#[test]
fn a_secret_host_must_name_a_reachable_host() {
    for (stored, expected) in [
        (
            json!({"token": "t", "host": "api.sentry.io"}),
            "api.sentry.io",
        ),
        (
            json!({"token": "t", "host": "https://API.Sentry.io:443/api"}),
            "api.sentry.io",
        ),
    ] {
        assert_eq!(
            readable_host(&stored).ok().as_deref(),
            Some(expected),
            "{stored}"
        );
    }
    for stored in [
        json!({"token": "t", "host": 443}),
        json!({"token": "t", "host": "https://"}),
        json!({"token": "t", "host": ""}),
    ] {
        let refused = readable_host(&stored).expect_err("no host a request reaches");
        assert_eq!(
            refused.code(),
            af_core::error_code::INVALID_REQUEST,
            "{stored}"
        );
    }
}

#[test]
fn should_refuse_access_to_secret_without_host() {
    let refused =
        readable_host(&json!({"token": "t"})).expect_err("a host-less secret cannot be asked for");
    assert_eq!(refused.code(), af_core::error_code::INVALID_REQUEST);
    assert!(
        refused.detail().contains("agentsfleet secrets update"),
        "{}",
        refused.detail()
    );
}
