//! Best-effort Zoho Desk organization discovery and webhook lifecycle calls.

use af_core::json::non_empty_str;
use serde_json::{Value, json};

use crate::endpoint;

use super::{REGISTRATION_TIMEOUT, send_registration_json};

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
    let parsed = send_registration_json(
        request,
        "zoho",
        "connector_webhook_registration_skipped",
        "org_lookup_transport_error",
    )
    .await?;
    parsed
        .get("data")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(zoho_id_field)
}

fn zoho_id_field(object: &Value) -> Option<String> {
    non_empty_str(object, "id").map(str::to_owned).or_else(|| {
        object
            .get("id")
            .and_then(Value::as_i64)
            .map(|n| n.to_string())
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
    let parsed = send_registration_json(
        request,
        "zoho",
        "connector_webhook_registration_skipped",
        "transport_error",
    )
    .await?;
    zoho_id_field(&parsed)
}

/// Best-effort Zoho Desk webhook deletion for mid-flight orphan cleanup
/// (`DELETE {api_base}/api/v1/webhooks/{webhook_id}`).
pub async fn unregister_zoho(
    client: &reqwest::Client,
    pinned: Option<&str>,
    api_base: &str,
    org_id: &str,
    access_token: &str,
    webhook_id: &str,
) {
    let (provider, event) = ("zoho", "connector_webhook_unregister_failed");
    let valid_segment = !webhook_id.is_empty()
        && !webhook_id.contains(['/', '?', '#'])
        && !webhook_id.contains("..");
    let raw = format!(
        "{}/api/v1/webhooks/{webhook_id}",
        api_base.trim_end_matches('/')
    );
    let Some(target) = valid_segment
        .then(|| endpoint::redirected(&raw, pinned))
        .flatten()
    else {
        let reason = "invalid_url";
        tracing::warn!(provider, reason, event);
        return;
    };
    match client
        .delete(target)
        .header(
            reqwest::header::AUTHORIZATION,
            format!("Zoho-oauthtoken {access_token}"),
        )
        .header("orgId", org_id)
        .timeout(REGISTRATION_TIMEOUT)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {}
        Ok(resp) => {
            let status = resp.status().as_u16();
            tracing::warn!(provider, status, event);
        }
        Err(_transport) => {
            let reason = "transport_error";
            tracing::warn!(provider, reason, event);
        }
    }
}
