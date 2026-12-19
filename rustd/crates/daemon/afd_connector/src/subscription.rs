//! Subscription-flow URL construction and return-time user-key validation.
//!
//! Pushover does not run an OAuth code exchange. Instead, the browser visits a
//! Pushover subscription URL carrying our signed state in `success` and
//! `failure` callback URLs, and returns with `pushover_user_key` or
//! `pushover_unsubscribed=1`. We validate the returned key against
//! `users/validate.json` before storing anything in the workspace vault.

use std::time::Duration;

use af_crypto::secret::SecretString;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde_json::{Value, json};
use url::Url;

use crate::endpoint;
use crate::error::{self, Result};
use crate::provider::Provider;
use crate::registry::SubscriptionFlow;

/// Query parameter carrying the URL the browser returns to on subscribe.
pub const PARAM_SUCCESS: &str = "success";

/// Query parameter carrying the URL the browser returns to when declined.
pub const PARAM_FAILURE: &str = "failure";

/// Query parameter carrying the signed connect state.
pub const PARAM_STATE: &str = "state";

/// Query parameter marking a declined subscription return.
pub const PARAM_ERROR: &str = "error";

/// Failure value attached to the `failure` callback URL.
pub const ERROR_DENIED: &str = "denied";

/// Parameter carrying the returned Pushover user key.
pub const PARAM_USER_KEY: &str = "pushover_user_key";

/// Parameter marking a subscriber who unsubscribed at Pushover.
pub const PARAM_UNSUBSCRIBED: &str = "pushover_unsubscribed";

/// Timeout for validating a returned user key at `users/validate.json`.
const VALIDATE_TIMEOUT: Duration = Duration::from_secs(10);

const JSON_MEDIA_TYPE: &str = "application/json";

/// Whether `code` is a non-empty, single-segment subscription identifier safe
/// to append as a path segment on the subscription base URL.
#[must_use]
pub fn is_valid_code(code: &str) -> bool {
    !code.is_empty()
        && code.trim() == code
        && !code.bytes().any(|byte| {
            byte.is_ascii_control()
                || byte.is_ascii_whitespace()
                || matches!(byte, b'/' | b'\\' | b'?' | b'#' | b'@')
        })
}

/// Normalizes a returned subscription user key, refusing absent or blank values.
#[must_use]
pub fn usable_user_key(raw: Option<&SecretString>) -> Option<SecretString> {
    let trimmed = raw?.expose().trim();
    (!trimmed.is_empty()).then(|| SecretString::new(trimmed.to_owned()))
}

/// Composes the subscription URL carrying signed-state `success` and `failure`
/// callback URLs.
#[must_use]
pub fn subscribe_url(
    flow: SubscriptionFlow,
    subscription_code: &str,
    redirect_uri: &str,
    state: &str,
) -> Option<String> {
    if !is_valid_code(subscription_code) || state.is_empty() {
        return None;
    }
    let mut success = Url::parse(redirect_uri).ok()?;
    success.query_pairs_mut().append_pair(PARAM_STATE, state);

    let mut failure = Url::parse(redirect_uri).ok()?;
    failure
        .query_pairs_mut()
        .append_pair(PARAM_STATE, state)
        .append_pair(PARAM_ERROR, ERROR_DENIED);

    let mut subscribe = Url::parse(flow.subscription_base_url).ok()?;
    subscribe
        .path_segments_mut()
        .ok()?
        .pop_if_empty()
        .push(subscription_code);
    subscribe
        .query_pairs_mut()
        .append_pair(PARAM_SUCCESS, success.as_str())
        .append_pair(PARAM_FAILURE, failure.as_str());
    Some(subscribe.into())
}

/// Validates a returned Pushover user key against `users/validate.json` before
/// landing it in the workspace vault.
///
/// Returns `Ok(true)` only when Pushover responds `2xx` with `{"status": 1}`.
///
/// # Errors
/// Returns `VendorUnreachable` on transport/timeout failures, `ExchangeRefused`
/// on non-2xx HTTP status (including Pushover's 400 for an invalid user key),
/// or `GrantUnreadable` if a pinned test endpoint is malformed.
pub async fn validate_user_key(
    client: &reqwest::Client,
    pinned: Option<&str>,
    validate_url: &str,
    token: &SecretString,
    user_key: &SecretString,
) -> Result<bool> {
    let Some(target) = endpoint::redirected(validate_url, pinned) else {
        return Err(error::exchange_unreadable());
    };
    let payload = json!({
        "token": token.expose(),
        "user": user_key.expose(),
    });
    let body = serde_json::to_vec(&payload)?;
    let answer = client
        .post(target)
        .header(CONTENT_TYPE, JSON_MEDIA_TYPE)
        .header(ACCEPT, JSON_MEDIA_TYPE)
        .timeout(VALIDATE_TIMEOUT)
        .body(body)
        .send()
        .await
        .inspect_err(|_source| {
            let error_code = af_core::error_code::CONNECTOR_VENDOR_DEADLINE.as_str();
            let provider = Provider::Pushover.id();
            let event = "connector_subscription_validate_unreachable";
            tracing::warn!(error_code, provider, event);
        })?;
    let status = answer.status();
    if !status.is_success() {
        let error_code = af_core::error_code::CONNECTOR_OAUTH_EXCHANGE_FAILED.as_str();
        let refused = status.as_u16();
        let provider = Provider::Pushover.id();
        let event = "connector_subscription_validate_refused";
        tracing::warn!(error_code, provider, status = refused, event);
        return Err(error::exchange_refused(refused));
    }
    let text = answer.text().await?;
    let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
        return Err(error::exchange_unreadable());
    };
    Ok(parsed.get("status").and_then(Value::as_i64) == Some(1))
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
    )]

    use af_crypto::secret::SecretString;
    use url::Url;

    use super::{
        ERROR_DENIED, PARAM_ERROR, PARAM_FAILURE, PARAM_STATE, PARAM_SUCCESS, is_valid_code,
        subscribe_url, usable_user_key,
    };
    use crate::provider::Provider;
    use crate::registry::Archetype;

    const REDIRECT: &str = "https://app.example.test/api/connectors/pushover/callback";

    fn subscription_flow(provider: Provider) -> Option<crate::registry::SubscriptionFlow> {
        match provider.archetype() {
            Archetype::Subscription(flow) => Some(flow),
            Archetype::Oauth2(_) | Archetype::AppInstall(_) => None,
        }
    }

    #[test]
    fn subscribe_url_carries_code_and_encoded_success_and_failure_callbacks() {
        assert!(subscription_flow(Provider::Slack).is_none());
        let flow = subscription_flow(Provider::Pushover).expect("pushover is a subscription");
        let built = subscribe_url(flow, "sub-code-42", REDIRECT, "signed.state")
            .expect("valid inputs build subscribe URL");
        let parsed = Url::parse(&built).expect("valid URL");
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("pushover.net"));
        assert_eq!(parsed.path(), "/subscribe/sub-code-42");

        let pairs: std::collections::BTreeMap<_, _> = parsed.query_pairs().into_owned().collect();
        let success = Url::parse(pairs.get(PARAM_SUCCESS).expect("success")).expect("success URL");
        let success_pairs: std::collections::BTreeMap<_, _> =
            success.query_pairs().into_owned().collect();
        assert_eq!(
            success_pairs.get(PARAM_STATE).map(String::as_str),
            Some("signed.state")
        );
        assert!(!success_pairs.contains_key(PARAM_ERROR));

        let failure = Url::parse(pairs.get(PARAM_FAILURE).expect("failure")).expect("failure URL");
        let failure_pairs: std::collections::BTreeMap<_, _> =
            failure.query_pairs().into_owned().collect();
        assert_eq!(
            failure_pairs.get(PARAM_STATE).map(String::as_str),
            Some("signed.state")
        );
        assert_eq!(
            failure_pairs.get(PARAM_ERROR).map(String::as_str),
            Some(ERROR_DENIED)
        );
    }

    #[test]
    fn rejects_empty_or_path_breaking_subscription_codes() {
        let flow = subscription_flow(Provider::Pushover).expect("pushover is a subscription");
        for bad in ["", " ", "a/b", "a?x=1", "a#frag", "a\\b", "user@host"] {
            assert!(!is_valid_code(bad), "code `{bad}` must be rejected");
            assert_eq!(subscribe_url(flow, bad, REDIRECT, "st"), None);
        }
        assert_eq!(subscribe_url(flow, "valid-code", REDIRECT, ""), None);
    }

    #[test]
    fn should_refuse_subscription_return_without_a_user_key() {
        let empty = SecretString::new(String::new());
        let blank = SecretString::new("   \t\n ".to_owned());
        let valid = SecretString::new("  uQiRzpo4DXghDmr9QzzfQu27cmVRsG  ".to_owned());

        assert!(usable_user_key(None).is_none());
        assert!(usable_user_key(Some(&empty)).is_none());
        assert!(usable_user_key(Some(&blank)).is_none());
        assert_eq!(
            usable_user_key(Some(&valid)).map(|key| key.expose().to_owned()),
            Some("uQiRzpo4DXghDmr9QzzfQu27cmVRsG".to_owned()),
        );
    }

    #[tokio::test]
    async fn validate_user_key_handles_malformed_url_unreachable_and_non_json()
    -> Result<(), Box<dyn std::error::Error>> {
        let client = afd_identity::direct(std::time::Duration::from_secs(5)).build()?;
        let token = SecretString::new("app-tok".to_owned());
        let user = SecretString::new("user-key-123".to_owned());

        let malformed = super::validate_user_key(
            &client,
            Some("not-a-valid-url"),
            "https://api.pushover.net/1/users/validate.json",
            &token,
            &user,
        )
        .await
        .err()
        .ok_or("malformed pinned url must fail")?;
        assert!(malformed.to_string().contains("grant"));

        // Bind then drop to guarantee an unreachable loopback port.
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let closed_addr = closed.local_addr()?;
        drop(closed);
        let unreachable = super::validate_user_key(
            &client,
            Some(&format!("http://{closed_addr}")),
            "https://api.pushover.net/1/users/validate.json",
            &token,
            &user,
        )
        .await;
        assert!(unreachable.err().is_some());

        // 200 OK with non-JSON body returns unreadable error.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let app = axum::Router::new().fallback(async || (axum::http::StatusCode::OK, "not-json"));
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let _served = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _stopped = stop_rx.await;
                })
                .await;
        });
        let non_json = super::validate_user_key(
            &client,
            Some(&format!("http://{addr}")),
            "https://api.pushover.net/1/users/validate.json",
            &token,
            &user,
        )
        .await;
        let _sent = stop_tx.send(());
        let _joined = server.await;
        assert!(non_json.err().is_some());
        Ok(())
    }
}
