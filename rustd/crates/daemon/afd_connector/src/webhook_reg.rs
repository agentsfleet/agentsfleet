//! Best-effort webhook auto-registration and organization discovery for OAuth
//! connectors (`M269_002` §1).
//!
//! Jira Cloud and Zoho Desk register webhooks per tenant site/organization
//! rather than per platform app. On Connect we mint a fresh 256-bit signing
//! secret, register the webhook against the provider's API when reachable, and
//! store the secret (and optional remote webhook ID) inside the workspace's
//! sealed grant handle so Disconnect cleans up both sides.

use std::time::Duration;

use af_core::json::non_empty_str;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use serde_json::{Value, json};

use crate::endpoint;
use crate::error::Result;
use crate::provider::Provider;

/// Timeout for best-effort Connect/Disconnect webhook registration calls so a
/// slow vendor endpoint never stalls an OAuth callback.
const REGISTRATION_TIMEOUT: Duration = Duration::from_secs(4);

/// Bytes of entropy behind a generated per-workspace webhook signing secret.
const SECRET_BYTES: usize = 32;

/// Handle field storing the per-workspace webhook signing secret (`Jira`, `Zoho`).
pub const HANDLE_WEBHOOK_SECRET: &str = "webhook_signing_secret";

/// Handle field storing the remote webhook identifier returned by the vendor.
pub const HANDLE_WEBHOOK_ID: &str = "webhook_id";

/// Handle field storing the Zoho Desk organization identifier (`orgId`).
pub const HANDLE_ORG_ID: &str = "org_id";

/// Handle field storing the Zoho API domain returned during OAuth exchange.
pub const HANDLE_API_DOMAIN: &str = "api_domain";

/// Default Zoho Desk API base when the OAuth answer omits `api_domain`.
pub const ZOHO_DEFAULT_API_BASE: &str = "https://desk.zoho.com";

/// Default Linear GraphQL endpoint.
pub const LINEAR_GRAPHQL_ENDPOINT: &str = "https://api.linear.app/graphql";

/// Optional workspace vault secret name fallback for per-workspace webhook secrets.
#[must_use]
pub const fn webhook_secret_key(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Jira => Some("jira-webhook-secret"),
        Provider::Zoho => Some("zoho-webhook-secret"),
        Provider::Slack
        | Provider::GitHub
        | Provider::Linear
        | Provider::NotionMcp
        | Provider::SentryMcp => None,
    }
}

/// Generates a fresh 256-bit hex signing secret for a workspace webhook.
///
/// # Errors
/// Reports a host short of cryptographic entropy.
pub fn generate_secret(entropy: &Entropy) -> Result<SecretString> {
    let mut bytes = [0_u8; SECRET_BYTES];
    entropy.fill(&mut bytes)?;
    Ok(SecretString::new(hex::encode(bytes)))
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

/// Best-effort Jira Cloud webhook registration (`POST /ex/jira/{cloud_id}/rest/api/3/webhook`).
pub async fn register_jira(
    client: &reqwest::Client,
    pinned: Option<&str>,
    cloud_id: &str,
    access_token: &str,
    webhook_url: &str,
    signing_secret: &SecretString,
) -> Option<String> {
    let raw = format!("https://api.atlassian.com/ex/jira/{cloud_id}/rest/api/3/webhook");
    let target = endpoint::redirected(&raw, pinned)?;
    let payload = json!({
        "url": webhook_url,
        "webhooks": [{
            "events": ["jira:issue_created", "comment_created"],
            "jqlFilter": "issuetype != \"__agentsfleet_none__\"",
        }],
        "secret": signing_secret.expose(),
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

/// Best-effort Jira Cloud webhook deletion on Disconnect.
pub async fn unregister_jira(
    client: &reqwest::Client,
    pinned: Option<&str>,
    cloud_id: &str,
    access_token: &str,
    webhook_id: &str,
) {
    let raw = format!("https://api.atlassian.com/ex/jira/{cloud_id}/rest/api/3/webhook");
    let Some(target) = endpoint::redirected(&raw, pinned) else {
        return;
    };
    let id_value: Value = webhook_id
        .parse::<i64>()
        .map_or_else(|_| Value::String(webhook_id.to_owned()), Value::from);
    let Ok(body) = serde_json::to_vec(&json!({ "webhookIds": [id_value] })) else {
        return;
    };
    let _ignored = client
        .delete(target)
        .bearer_auth(access_token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .timeout(REGISTRATION_TIMEOUT)
        .body(body)
        .send()
        .await;
}

/// Best-effort Zoho Desk organization discovery (`GET {api_base}/api/v1/organizations`).
pub async fn resolve_zoho_org_id(
    client: &reqwest::Client,
    pinned: Option<&str>,
    api_base: &str,
    access_token: &str,
) -> Option<String> {
    let raw = format!("{}/api/v1/organizations", api_base.trim_end_matches('/'));
    let target = endpoint::redirected(&raw, pinned)?;
    let request = client
        .get(target)
        .header(
            reqwest::header::AUTHORIZATION,
            format!("Zoho-oauthtoken {access_token}"),
        )
        .header(reqwest::header::ACCEPT, "application/json");
    let parsed = send_registration_json(request, "zoho", "org_lookup_transport_error").await?;
    parsed
        .get("data")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(|org| {
            non_empty_str(org, "id")
                .map(str::to_owned)
                .or_else(|| org.get("id").and_then(Value::as_i64).map(|n| n.to_string()))
        })
}

/// Best-effort Zoho Desk webhook registration (`POST {api_base}/api/v1/webhooks`).
pub async fn register_zoho(
    client: &reqwest::Client,
    pinned: Option<&str>,
    api_base: &str,
    org_id: &str,
    access_token: &str,
    webhook_url: &str,
    signing_secret: &SecretString,
) -> Option<String> {
    let raw = format!("{}/api/v1/webhooks", api_base.trim_end_matches('/'));
    let target = endpoint::redirected(&raw, pinned)?;
    let payload = json!({
        "name": "agentsfleet",
        "url": webhook_url,
        "subscriptions": {
            "Ticket_Add": null,
            "Ticket_Thread_Add": null,
        },
        "includeEventsFrom": ["AUTOMATION"],
        "isEnabled": true,
        "secret": signing_secret.expose(),
    });
    let body = serde_json::to_vec(&payload).ok()?;
    let request = client
        .post(target)
        .header(
            reqwest::header::AUTHORIZATION,
            format!("Zoho-oauthtoken {access_token}"),
        )
        .header("orgId", org_id)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body);
    let parsed = send_registration_json(request, "zoho", "transport_error").await?;
    non_empty_str(&parsed, "id").map(str::to_owned)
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
        tracing::warn!(
            provider = "jira",
            error_count,
            event = "connector_webhook_registration_rejected"
        );
    }
    created
}

/// Upper bound on extracted vendor error code tokens logged in diagnostics;
/// matches `af_core`'s bounded identifier cap so vendor responses cannot bloat
/// structured log indices or leak prose payloads.
const MAX_VENDOR_ERROR_CODE_BYTES: usize = 64;

/// Extracts a bounded, non-secret alphanumeric vendor error code (`errorCode` or `code`)
/// from a non-2xx JSON response body for structured diagnostics.
pub(crate) fn extract_vendor_error_code(body: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let raw = non_empty_str(&parsed, "errorCode").or_else(|| non_empty_str(&parsed, "code"))?;
    let valid = raw.len() <= MAX_VENDOR_ERROR_CODE_BYTES
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'));
    valid.then(|| raw.to_owned())
}
