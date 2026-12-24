use super::{check_destination, grant};
use crate::registry::test_apps::hosted_app;
use crate::{Provider, mcp::AuthKind};
use jiff::Timestamp;
use serde_json::json;

#[test]
fn only_bearer_responses_with_usable_lifetimes_become_hosted_grants() -> Result<(), &'static str> {
    let provider = hosted_app("notion-mcp");
    let now = Timestamp::UNIX_EPOCH;
    for response in [
        json!({"access_token":"token"}),
        json!({"token_type":"basic","access_token":"token"}),
        json!({"token_type":"Bearer","access_token":"  "}),
        json!({"token_type":"Bearer","access_token":"token","expires_in":-1}),
        json!({"token_type":"Bearer","access_token":"token","expires_in":i64::MAX}),
    ] {
        assert!(grant(provider, &response, now).is_none());
    }
    let response =
        json!({"token_type":"BEARER","access_token":" token ","refresh_token":"","expires_in":0});
    let held = grant(provider, &response, now).ok_or("valid grant")?;
    assert_eq!(held.handle.get("access_token"), Some(&json!("token")));
    assert_eq!(held.handle.get("expires_at_ms"), Some(&json!(0)));
    assert!(!held.handle.contains_key("refresh_token"));
    assert!(!held.handle.contains_key("integration"));
    assert!(!held.handle.contains_key("resource"));
    Ok(())
}

#[test]
fn hosted_credentials_are_bound_to_the_provider_resource_and_bearer_auth()
-> Result<(), Box<dyn std::error::Error>> {
    let provider = hosted_app("notion-mcp");
    let endpoint = provider.mcp_resource().ok_or("hosted resource")?;
    let elsewhere = "https://docs.example.com/mcp";
    let key = provider.grant_key();
    check_destination(Some(provider), key, endpoint, AuthKind::BearerSecret)?;
    check_destination(None, "docs-token", elsewhere, AuthKind::HeaderSecret)?;
    assert!(check_destination(Some(provider), key, endpoint, AuthKind::HeaderSecret).is_err());
    assert!(check_destination(Some(provider), key, elsewhere, AuthKind::BearerSecret).is_err());
    for managed in [Provider::Slack.grant_key(), afd_vault::CHECKPOINT_KEY_NAME] {
        assert!(check_destination(None, managed, elsewhere, AuthKind::BearerSecret).is_err());
    }
    Ok(())
}
