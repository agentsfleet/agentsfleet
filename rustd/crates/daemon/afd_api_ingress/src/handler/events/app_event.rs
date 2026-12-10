//! `EventProducer::AppEvent` inbound deliveries for Linear, Jira, and Zoho Desk
//! (`M269_002` §1).
//!
//! Signature verification runs over raw bytes BEFORE any payload routing or
//! turn admission. Self-authored outbound replies carrying the hidden turn
//! marker are dropped with `connector_self_loop_dropped` before creating turns.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_core::json::non_empty_str;
use af_webhook::Scheme;
use afd_api_wire::ingress::{Accepted, EventsAnswer};
use afd_connector::Provider;
use afd_ingress::{Delivery, Fanout, Surface};
use axum::Json;
use axum::body::Bytes;
use axum::response::{IntoResponse as _, Response};
use http::{HeaderMap, StatusCode};
use serde_json::Value;

use super::app_event_parse::{AppEvent, ParsedAppEvent, extract_zoho_org_id, parse};
use super::{REASON_UNREADABLE, dropped};
use crate::handler::{Refusal, webhook};
use crate::services::{IngressPlane, WebhookIngress as _};

pub(crate) use super::app_event_parse::{REASON_SELF_LOOP, contains_self_marker};

const EVENT_APPEND: &str = "connector_app_event_append_failed";
const EVENT_SELF_LOOP: &str = "connector_self_loop_dropped";
const REASON_ACCOUNT_NOT_MAPPED: &str = "account_not_mapped";
const HEADER_JIRA_CLOUD_ID: &str = "x-jira-cloud-id";
const HEADER_ZOHO_ORG_ID: &str = "x-zoho-org-id";

/// Logs a dropped self-authored comment without logging payload text.
pub(crate) fn log_self_loop(provider: &str, workspace_id: &str) {
    let event = EVENT_SELF_LOOP;
    tracing::info!(provider, workspace_id, event);
}

/// Verifies and routes an `EventProducer::AppEvent` delivery for Linear, Jira,
/// or Zoho Desk.
///
/// # Errors
/// Returns webhook verification refusals (401/503) or datastore failures.
pub(crate) async fn receive<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    scheme: Scheme,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<Response, Refusal> {
    let account_hint = account_hint_for_verification(provider, headers, &body);
    let proven = webhook::verified_app_event_delivery(
        services,
        provider,
        scheme,
        account_hint.as_deref(),
        headers,
        body,
    )
    .await?;
    let Ok(envelope) = serde_json::from_slice::<Value>(&proven.body) else {
        return Ok(dropped(provider, &proven.body, REASON_UNREADABLE));
    };

    let event = match parse(provider, &envelope, &proven.body) {
        ParsedAppEvent::Accept(event) => event,
        ParsedAppEvent::SelfLoop { account_id } => {
            let workspace_label = resolve_workspace(services, provider, &account_id, &proven)
                .await?
                .map_or_else(|| account_id.clone(), |id| id.as_str().to_owned());
            log_self_loop(provider.id(), &workspace_label);
            return Ok(dropped(provider, &proven.body, REASON_SELF_LOOP));
        }
        ParsedAppEvent::Drop(reason) => return Ok(dropped(provider, &proven.body, reason)),
    };

    let Some(workspace) = resolve_workspace(services, provider, &event.account_id, &proven).await?
    else {
        return Ok(dropped(provider, &proven.body, REASON_ACCOUNT_NOT_MAPPED));
    };

    let Fanout::To(fleets) = services
        .ingress()
        .provider_subscribers(&workspace, provider.id(), &event.event_name)
        .await
        .map_err(Refusal::at(EVENT_APPEND))?
    else {
        return Ok(dropped(
            provider,
            &proven.body,
            error_code::WEBHOOK_SUBSCRIPTION_NOT_FOUND.as_str(),
        ));
    };

    deliver_to_fleets(services, provider, &fleets, &event).await
}

async fn resolve_workspace<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    account_id: &str,
    proof: &webhook::verify_platform::ProvenEvent,
) -> Result<Option<Uuid7>, Refusal> {
    let workspace = services
        .ingress()
        .installation_workspace(provider.id(), account_id)
        .await
        .map_err(Refusal::at(EVENT_APPEND))?;
    proof.authorize(workspace)
}

async fn deliver_to_fleets<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    fleets: &[afd_ingress::Binding],
    event: &AppEvent,
) -> Result<Response, Refusal> {
    let mut first_turn: Option<(Uuid7, bool)> = None;
    for binding in fleets {
        let admitted = services
            .ingress()
            .deliver_with_reply(
                Surface::App,
                binding,
                &Delivery {
                    event_id: &event.event_id,
                    actor: &event.actor,
                    request_json: &event.digest_json,
                },
                Some((provider.id(), &event.reply_address)),
            )
            .await
            .map_err(Refusal::at(EVENT_APPEND))?;
        if first_turn.is_none() {
            first_turn = Some((admitted.stored.id, admitted.replayed));
        }
    }

    let Some((turn_id, replayed)) = first_turn else {
        return Ok(dropped(
            provider,
            &Bytes::new(),
            error_code::WEBHOOK_SUBSCRIPTION_NOT_FOUND.as_str(),
        ));
    };
    Ok((
        StatusCode::OK,
        Json(EventsAnswer::Accepted(Accepted {
            turn_id: Cow::Owned(turn_id.into()),
            replayed,
        })),
    )
        .into_response())
}

/// Extracts an unverified tenant account lookup key (`cloudId` / `orgId`) ONLY
/// to fetch the workspace's webhook signing secret for per-workspace HMAC
/// verification (`Jira`, `Zoho`). Never trusted until the HMAC verifies.
fn account_hint_for_verification(
    provider: Provider,
    headers: &HeaderMap,
    body: &Bytes,
) -> Option<String> {
    match provider {
        Provider::Jira => {
            if let Some(cloud) = webhook::text(headers, HEADER_JIRA_CLOUD_ID) {
                return Some(cloud.to_owned());
            }
            let raw: Value = serde_json::from_slice(body).ok()?;
            non_empty_str(&raw, "cloudId")
                .or_else(|| non_empty_str(&raw, "cloud_id"))
                .map(str::to_owned)
        }
        Provider::Zoho => {
            if let Some(org) = webhook::text(headers, HEADER_ZOHO_ORG_ID) {
                return Some(org.to_owned());
            }
            let raw: Value = serde_json::from_slice(body).ok()?;
            extract_zoho_org_id(&raw)
        }
        Provider::Linear
        | Provider::Slack
        | Provider::GitHub
        | Provider::NotionMcp
        | Provider::SentryMcp => None,
    }
}

#[cfg(test)]
mod tests {
    use afd_connector::Provider;
    use serde_json::json;

    use super::super::app_event_parse::{ParsedAppEvent, parse};
    use super::REASON_SELF_LOOP;
    use crate::handler::webhook::github::{self, Ingest, Policy};

    /// Dimension 1.3: bot's own outbound comment echoed back as a webhook is
    /// dropped across GitHub, Linear, Jira, and Zoho.
    #[test]
    fn should_drop_self_authored_comment_events() {
        let marker_body = "Done! <!-- agentsfleet:turn:01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f -->";

        let linear = json!({
            "organizationId": "org-1",
            "type": "Comment",
            "action": "create",
            "data": { "id": "c-1", "issueId": "iss-1", "body": marker_body }
        });
        assert!(matches!(
            parse(Provider::Linear, &linear, b"{}"),
            ParsedAppEvent::SelfLoop { .. }
        ));

        let jira = json!({
            "cloudId": "cloud-1",
            "webhookEvent": "comment_created",
            "issue": { "key": "OPS-42" },
            "comment": { "body": marker_body }
        });
        assert!(matches!(
            parse(Provider::Jira, &jira, b"{}"),
            ParsedAppEvent::SelfLoop { .. }
        ));

        let zoho = json!({
            "orgId": "9001",
            "eventType": "Ticket_Thread_Add",
            "payload": { "ticketId": "tk-7", "content": marker_body }
        });
        assert!(matches!(
            parse(Provider::Zoho, &zoho, b"{}"),
            ParsedAppEvent::SelfLoop { .. }
        ));

        let github_payload = json!({
            "action": "created",
            "repository": { "full_name": "acme/web" },
            "issue": { "number": 12, "title": "Fix bug" },
            "comment": {
                "id": 99,
                "body": marker_body,
                "user": { "login": "agentsfleet[bot]", "type": "Bot" }
            }
        });
        let raw = serde_json::to_vec(&github_payload).unwrap_or_default();
        let classified = github::Delivery::read("issue_comment", &raw)
            .map(|d| d.classify(Policy::AppIngress, jiff::Timestamp::UNIX_EPOCH));
        assert!(matches!(classified, Ok(Ingest::Ignore(REASON_SELF_LOOP))));
    }
}
