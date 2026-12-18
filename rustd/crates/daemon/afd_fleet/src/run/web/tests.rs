//! Web dispatch resources and the bounded failures a caller can act on.
#![expect(
    clippy::expect_used,
    reason = "failed construction invalidates the test"
)]

use std::error::Error as _;

use af_core::error_code;
use tokio::time::{Instant, timeout_at};

use super::{Web, failure, remaining};

#[tokio::test]
async fn concurrent_dispatches_initialize_one_pair_of_vendor_clients() {
    let web = Web::default();
    let (first, second) = tokio::join!(web.clients(), web.clients());
    assert!(std::ptr::eq(
        first.expect("guarded vendor clients"),
        second.expect("same guarded vendor clients")
    ));
}

#[tokio::test]
async fn exhausted_time_and_an_expired_request_refuse_local_fallback() {
    let now = Instant::now();
    let expired = timeout_at(now, std::future::pending::<()>())
        .await
        .expect_err("a stalled operation exceeded the deadline");
    let timeout = failure::deadline(expired);
    assert!(
        timeout
            .source()
            .is_some_and(<dyn std::error::Error>::is::<tokio::time::error::Elapsed>)
    );
    for failure in [remaining(now).expect_err("no time remains"), timeout] {
        assert_eq!(failure.code(), error_code::WEB_DEADLINE_EXCEEDED);
        let web = failure.web_failure().expect("web problem");
        assert_eq!(failure.detail(), "The web tool deadline expired.");
        assert!(!web.local_read_permitted());
        assert_eq!(web.retry_after(), None);
    }
}

#[test]
fn a_vendor_client_configuration_error_is_preserved_for_the_operator() {
    let invalid = reqwest::Url::parse("no endpoint").expect_err("relative endpoint");
    let error = failure::client(invalid.into());
    assert_eq!(error.code(), error_code::WEB_VENDOR_UNCONFIGURED);
    assert!(
        error
            .source()
            .is_some_and(<dyn std::error::Error>::is::<af_providers::Error>)
    );
    assert_eq!(error.detail(), "No web vendor is configured.");
    assert!(
        !error
            .web_failure()
            .expect("web problem")
            .local_read_permitted()
    );
}

#[test]
fn vendor_label_and_vault_name_differ() {
    assert_eq!(super::VendorName::Parallel.name(), "parallel");
    assert_eq!(super::VendorName::Parallel.vault_name(), "search-parallel");
    assert_eq!(super::VendorName::Exa.name(), "exa");
    assert_eq!(super::VendorName::Exa.vault_name(), "search-exa");
}
