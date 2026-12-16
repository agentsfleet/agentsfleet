//! Best-effort webhook auto-registration, refresh, cleanup, and organization
//! discovery for OAuth connectors.
//!
//! Jira Cloud and Zoho Desk register webhooks per tenant site/organization
//! rather than per platform app:
//! - Jira Cloud OAuth 2.0 dynamic webhooks accept no `"secret"` field, sign
//!   deliveries with `Authorization: Bearer <HS256 JWT>` using `jira-app`'s
//!   `client_secret`, and expire after 30 days unless refreshed via
//!   `PUT /rest/api/3/webhook/refresh`.
//! - Zoho Desk webhooks accept no `"secret"` field, probe the callback URL with
//!   `GET` expecting `200 OK`, and sign deliveries via `X-ZDesk-JWT` (`RS256`
//!   verified against `{desk_domain}/.well-known/jwks.json`).

use std::time::Duration;

use af_core::json::non_empty_str;
use serde_json::{Value, json};

use crate::endpoint;
use crate::provider::Provider;

#[path = "webhook_reg_zoho.rs"]
mod zoho_reg;

pub use self::zoho_reg::{register_zoho, resolve_zoho_org_id, unregister_zoho};

/// Timeout for best-effort Connect/Disconnect/Refresh webhook calls so a slow
/// vendor endpoint never stalls an OAuth callback or shutdown drain.
const REGISTRATION_TIMEOUT: Duration = Duration::from_secs(4);

/// Metadata field storing the remote provider webhook identifier (`Jira`, `Zoho`).
pub const HANDLE_WEBHOOK_ID: &str = "webhook_id";

/// Metadata field storing the Zoho Desk organization identifier (`orgId`).
pub const HANDLE_ORG_ID: &str = "org_id";

/// Metadata field storing the Zoho API domain returned during OAuth exchange.
pub const HANDLE_API_DOMAIN: &str = "api_domain";

/// Default Zoho Desk API base when the OAuth answer omits `api_domain`.
pub const ZOHO_DEFAULT_API_BASE: &str = "https://desk.zoho.com";

/// Default Linear GraphQL endpoint.
pub const LINEAR_GRAPHQL_ENDPOINT: &str = "https://api.linear.app/graphql";

/// Optional workspace vault secret name for manual Admin UI HMAC webhooks.
#[must_use]
pub const fn webhook_secret_key(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Jira => Some("jira-webhook-secret"),
        Provider::Zoho
        | Provider::Slack
        | Provider::GitHub
        | Provider::Linear
        | Provider::NotionMcp
        | Provider::SentryMcp => None,
    }
}

/// Builds the public connector events URL from the deployment's API base URL.
///
/// Optionally attaches `account_id` so tenant-scoped webhook deliveries identify
/// their workspace even when a provider omits the account ID from its JSON body.
#[must_use]
pub fn events_url(
    api_base_url: &str,
    provider: Provider,
    account_id: Option<&str>,
) -> Option<String> {
    let parsed = reqwest::Url::parse(api_base_url).ok()?;
    let host = parsed.host_str()?;
    let port = parsed
        .port()
        .map_or_else(String::new, |port| format!(":{port}"));
    let mut url = reqwest::Url::parse(&format!(
        "{}://{host}{port}/v1/connectors/{}/events",
        parsed.scheme(),
        provider.id()
    ))
    .ok()?;
    if let Some(account) = account_id.filter(|value| !value.is_empty()) {
        url.query_pairs_mut().append_pair("account_id", account);
    }
    Some(url.into())
}

/// Sends a best-effort vendor webhook/org request and parses its JSON body,
/// logging a structured warning (without secrets) on transport or non-2xx failure.
async fn send_registration_json(
    request: reqwest::RequestBuilder,
    provider: &'static str,
    transport_reason: &'static str,
) -> Option<Value> {
    let response = match request.timeout(REGISTRATION_TIMEOUT).send().await {
        Ok(response) => response,
        Err(_transport) => {
            let event = "connector_webhook_registration_skipped";
            tracing::warn!(provider, reason = transport_reason, event);
            return None;
        }
    };
    if !response.status().is_success() {
        let status = response.status().as_u16();
        let vendor_error = response
            .text()
            .await
            .ok()
            .and_then(|body| extract_vendor_error_code(&body));
        let vendor_error_code = vendor_error.as_deref();
        let event = "connector_webhook_registration_skipped";
        tracing::warn!(provider, status, vendor_error_code, event);
        return None;
    }
    let text = match response.text().await {
        Ok(text) => text,
        Err(_read) => {
            tracing::warn!(
                provider,
                reason = "body_read_failed",
                event = "connector_webhook_registration_skipped"
            );
            return None;
        }
    };
    match serde_json::from_str(&text) {
        Ok(value) => Some(value),
        Err(_decode) => {
            tracing::warn!(
                provider,
                reason = "json_decode_failed",
                event = "connector_webhook_registration_skipped"
            );
            None
        }
    }
}

/// Encodes a Jira webhook identifier as numeric when possible, else as string.
fn jira_webhook_id_value(webhook_id: &str) -> Value {
    webhook_id
        .parse::<i64>()
        .map_or_else(|_| Value::String(webhook_id.to_owned()), Value::from)
}

/// Best-effort Jira Cloud dynamic webhook registration
/// (`POST /ex/jira/{cloud_id}/rest/api/3/webhook`).
pub async fn register_jira(
    client: &reqwest::Client,
    pinned: Option<&str>,
    cloud_id: &str,
    access_token: &str,
    webhook_url: &str,
) -> Option<String> {
    let raw = format!("https://api.atlassian.com/ex/jira/{cloud_id}/rest/api/3/webhook");
    let target = endpoint::redirected(&raw, pinned)?;
    let payload = json!({
        "url": webhook_url,
        "webhooks": [{
            "events": ["jira:issue_created", "comment_created"],
            "jqlFilter": "issuetype != \"__agentsfleet_none__\"",
        }],
    });
    let body = serde_json::to_vec(&payload).ok()?;
    let request = client
        .post(target)
        .bearer_auth(access_token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::ACCEPT, "application/json")
        .body(body);
    let parsed = send_registration_json(request, "jira", "transport_error").await?;
    extract_jira_webhook_id(&parsed)
}

/// Extends a Jira Cloud dynamic webhook's 30-day expiry window
/// (`PUT /ex/jira/{cloud_id}/rest/api/3/webhook/refresh`).
///
/// Requires a non-empty `expirationDate` in the JSON response because Jira
/// returns `200 OK` even when every supplied `webhookIds` entry no longer exists.
pub async fn refresh_jira(
    client: &reqwest::Client,
    pinned: Option<&str>,
    cloud_id: &str,
    access_token: &str,
    webhook_id: &str,
) -> bool {
    let raw = format!("https://api.atlassian.com/ex/jira/{cloud_id}/rest/api/3/webhook/refresh");
    let Some(target) = endpoint::redirected(&raw, pinned) else {
        tracing::warn!(
            provider = "jira",
            reason = "invalid_url",
            event = "connector_webhook_refresh_failed"
        );
        return false;
    };
    let body = json!({ "webhookIds": [jira_webhook_id_value(webhook_id)] }).to_string();
    let request = client
        .put(target)
        .bearer_auth(access_token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::ACCEPT, "application/json")
        .body(body);
    let Some(parsed) = send_registration_json(request, "jira", "refresh_transport_error").await
    else {
        return false;
    };
    let confirmed = non_empty_str(&parsed, "expirationDate").is_some();
    if !confirmed {
        tracing::warn!(
            provider = "jira",
            reason = "missing_expiration_date",
            event = "connector_webhook_refresh_failed"
        );
    }
    confirmed
}

/// Best-effort Jira Cloud webhook deletion for mid-flight orphan cleanup.
pub async fn unregister_jira(
    client: &reqwest::Client,
    pinned: Option<&str>,
    cloud_id: &str,
    access_token: &str,
    webhook_id: &str,
) {
    let raw = format!("https://api.atlassian.com/ex/jira/{cloud_id}/rest/api/3/webhook");
    let Some(target) = endpoint::redirected(&raw, pinned) else {
        tracing::warn!(
            provider = "jira",
            reason = "invalid_url",
            event = "connector_webhook_unregister_failed"
        );
        return;
    };
    let body = json!({ "webhookIds": [jira_webhook_id_value(webhook_id)] }).to_string();
    match client
        .delete(target)
        .bearer_auth(access_token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .timeout(REGISTRATION_TIMEOUT)
        .body(body)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {}
        Ok(resp) => {
            let status = resp.status().as_u16();
            tracing::warn!(
                provider = "jira",
                status,
                event = "connector_webhook_unregister_failed"
            );
        }
        Err(_transport) => {
            tracing::warn!(
                provider = "jira",
                reason = "transport_error",
                event = "connector_webhook_unregister_failed"
            );
        }
    }
}

/// Best-effort Linear organization discovery (`viewer { organization { id } }`).
pub async fn resolve_linear_org_id(
    client: &reqwest::Client,
    pinned: Option<&str>,
    access_token: &str,
) -> Option<String> {
    let target = endpoint::redirected(LINEAR_GRAPHQL_ENDPOINT, pinned)?;
    let body = serde_json::to_vec(&json!({
        "query": "{ viewer { organization { id } } }"
    }))
    .ok()?;
    let response = client
        .post(target)
        .bearer_auth(access_token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .timeout(REGISTRATION_TIMEOUT)
        .body(body)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let text = response.text().await.ok()?;
    let parsed: Value = serde_json::from_str(&text).ok()?;
    parsed
        .get("data")
        .and_then(|d| d.get("viewer"))
        .and_then(|v| v.get("organization"))
        .and_then(|o| non_empty_str(o, "id"))
        .map(str::to_owned)
}

fn extract_jira_webhook_id(parsed: &Value) -> Option<String> {
    if let Some(id) = non_empty_str(parsed, "id") {
        return Some(id.to_owned());
    }
    let entry = parsed
        .get("webhookRegistrationResult")?
        .as_array()?
        .first()?;
    let created = entry
        .get("createdWebhookId")
        .and_then(Value::as_i64)
        .map(|id| id.to_string())
        .or_else(|| non_empty_str(entry, "createdWebhookId").map(str::to_owned));
    if created.is_none()
        && let Some(errors) = entry.get("errors").and_then(Value::as_array)
        && !errors.is_empty()
    {
        let error_count = errors.len();
        let provider = "jira";
        let event = "connector_webhook_registration_rejected";
        tracing::warn!(provider, error_count, event);
    }
    created
}

/// Upper bound on extracted vendor error code tokens logged in diagnostics;
/// matches `af_core`'s bounded identifier cap so vendor responses cannot bloat
/// structured log indices or leak prose payloads.
const MAX_VENDOR_ERROR_CODE_BYTES: usize = 64;

/// Extracts a bounded, non-secret alphanumeric vendor error code (`errorCode` or `code`)
/// from a non-2xx JSON response body for structured diagnostics.
fn extract_vendor_error_code(body: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let raw = non_empty_str(&parsed, "errorCode").or_else(|| non_empty_str(&parsed, "code"))?;
    let valid = raw.len() <= MAX_VENDOR_ERROR_CODE_BYTES
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'));
    valid.then(|| raw.to_owned())
}

#[cfg(test)]
#[path = "webhook_reg_tests.rs"]
mod tests;
