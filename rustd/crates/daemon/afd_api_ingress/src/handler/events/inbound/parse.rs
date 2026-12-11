//! Pure payload normalization and anti-loop classification for inbound app events.

use af_core::json::non_empty_str;
use afd_connector::Provider;
use axum::body::Bytes;
use http::HeaderMap;
use serde_json::{Value, json};

use crate::handler::events::REASON_UNREADABLE;
use crate::handler::webhook;

/// Hidden idempotency / anti-loop marker embedded in every outbound comment.
pub(crate) const TURN_MARKER_PREFIX: &str = "<!-- agentsfleet:turn:";
/// Drop reason for a bot's own comment echoed back by a provider webhook.
pub(crate) const REASON_SELF_LOOP: &str = "self_authored_comment";

/// Returns `true` when `text` contains an `agentsfleet` outbound turn marker.
#[must_use]
pub(crate) fn contains_self_marker(text: &str) -> bool {
    text.contains(TURN_MARKER_PREFIX)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ParsedInbound {
    Accept(InboundEvent),
    SelfLoop { account_id: String },
    Drop(&'static str),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct InboundEvent {
    pub(super) account_id: String,
    pub(super) event_name: String,
    pub(super) event_id: String,
    pub(super) actor: String,
    pub(super) digest_json: String,
    pub(super) reply_address: String,
}

/// Unverified account lookup key used strictly to fetch the workspace's HMAC secret.
pub(super) fn account_hint(
    provider: Provider,
    headers: &HeaderMap,
    body: &Bytes,
) -> Option<String> {
    match provider {
        Provider::Jira => webhook::text(headers, "x-jira-cloud-id")
            .map(str::to_owned)
            .or_else(|| {
                let raw: Value = serde_json::from_slice(body).ok()?;
                first_str(&raw, &["cloudId", "cloud_id"]).map(str::to_owned)
            }),
        Provider::Zoho => webhook::text(headers, "x-zoho-org-id")
            .map(str::to_owned)
            .or_else(|| {
                let raw: Value = serde_json::from_slice(body).ok()?;
                zoho_org_id(&raw)
            }),
        _ => None,
    }
}

pub(super) fn parse(provider: Provider, env: &Value, raw: &[u8]) -> ParsedInbound {
    match provider {
        Provider::Linear => parse_linear(env, raw),
        Provider::Jira => parse_jira(env, raw),
        Provider::Zoho => parse_zoho(env, raw),
        _ => ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT),
    }
}

fn parse_linear(env: &Value, raw: &[u8]) -> ParsedInbound {
    let Some(org) = non_empty_str(env, "organizationId") else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let Some(kind) = non_empty_str(env, "type") else {
        return ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    };
    let Some(data) = env.get("data") else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let action = non_empty_str(env, "action").unwrap_or("create");
    let event_id =
        non_empty_str(env, "webhookId").map_or_else(|| afd_ingress::replay_id(raw), str::to_owned);
    let url = non_empty_str(env, "url").unwrap_or_default();
    match kind {
        "Issue" => {
            let Some(id) = non_empty_str(data, "id") else {
                return ParsedInbound::Drop(REASON_UNREADABLE);
            };
            accept(
                org,
                "Issue",
                event_id,
                "linear-app",
                &json!({
                    "provider": "linear", "event": "Issue", "action": action, "issue_id": id,
                    "identifier": non_empty_str(data, "identifier").unwrap_or_default(),
                    "title": non_empty_str(data, "title").unwrap_or_default(),
                    "description": non_empty_str(data, "description").unwrap_or_default(), "url": url,
                }),
                &json!({ "issue_id": id }),
            )
        }
        "Comment" => {
            let body = non_empty_str(data, "body").unwrap_or_default();
            if contains_self_marker(body) {
                return ParsedInbound::SelfLoop {
                    account_id: org.to_owned(),
                };
            }
            let Some(id) = non_empty_str(data, "issueId") else {
                return ParsedInbound::Drop(REASON_UNREADABLE);
            };
            accept(
                org,
                "Comment",
                event_id,
                "linear-app",
                &json!({
                    "provider": "linear", "event": "Comment", "action": action, "issue_id": id,
                    "comment_id": non_empty_str(data, "id").unwrap_or_default(), "body": body, "url": url,
                }),
                &json!({ "issue_id": id }),
            )
        }
        _ => ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT),
    }
}

fn parse_jira(env: &Value, raw: &[u8]) -> ParsedInbound {
    let Some(cloud) = first_str(env, &["cloudId", "cloud_id"]) else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let Some(kind) = non_empty_str(env, "webhookEvent") else {
        return ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    };
    let Some(issue) = env.get("issue") else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let Some(key) = non_empty_str(issue, "key") else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let event_id = afd_ingress::replay_id(raw);
    let reply = json!({ "issue_key": key, "cloud_id": cloud });
    match kind {
        "jira:issue_created" | "issue_created" => {
            let fields = issue.get("fields");
            accept(
                cloud,
                "issue_created",
                event_id,
                "jira-app",
                &json!({
                    "provider": "jira", "event": "issue_created", "issue_key": key,
                    "summary": fields.and_then(|f| non_empty_str(f, "summary")).unwrap_or_default(),
                    "description": fields.and_then(|f| non_empty_str(f, "description")).unwrap_or_default(),
                }),
                &reply,
            )
        }
        "comment_created" | "jira:comment_created" => {
            let body = env
                .get("comment")
                .and_then(|c| non_empty_str(c, "body"))
                .unwrap_or_default();
            if contains_self_marker(body) {
                return ParsedInbound::SelfLoop {
                    account_id: cloud.to_owned(),
                };
            }
            accept(
                cloud,
                "comment_created",
                event_id,
                "jira-app",
                &json!({ "provider": "jira", "event": "comment_created", "issue_key": key, "body": body }),
                &reply,
            )
        }
        _ => ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT),
    }
}

fn parse_zoho(env: &Value, raw: &[u8]) -> ParsedInbound {
    let Some(org) = zoho_org_id(env) else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let Some(kind) = non_empty_str(env, "eventType") else {
        return ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    };
    let Some(payload) = env.get("payload") else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let event_id = afd_ingress::replay_id(raw);
    match kind {
        "Ticket_Add" => {
            let Some(ticket) = non_empty_str(payload, "id") else {
                return ParsedInbound::Drop(REASON_UNREADABLE);
            };
            accept(
                &org,
                "Ticket_Add",
                event_id,
                "zoho-app",
                &json!({
                    "provider": "zoho", "event": "Ticket_Add", "ticket_id": ticket,
                    "subject": non_empty_str(payload, "subject").unwrap_or_default(),
                    "description": non_empty_str(payload, "description").unwrap_or_default(),
                }),
                &json!({ "ticket_id": ticket, "org_id": org }),
            )
        }
        "Ticket_Thread_Add" => {
            let content = first_str(payload, &["content", "plainText"]).unwrap_or_default();
            if contains_self_marker(content) {
                return ParsedInbound::SelfLoop { account_id: org };
            }
            let Some(ticket) = first_str(payload, &["ticketId", "id"]) else {
                return ParsedInbound::Drop(REASON_UNREADABLE);
            };
            accept(
                &org,
                "Ticket_Thread_Add",
                event_id,
                "zoho-app",
                &json!({ "provider": "zoho", "event": "Ticket_Thread_Add", "ticket_id": ticket, "content": content }),
                &json!({ "ticket_id": ticket, "org_id": org }),
            )
        }
        _ => ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT),
    }
}

fn accept(
    account_id: &str,
    event_name: &str,
    event_id: String,
    actor: &str,
    digest: &Value,
    reply: &Value,
) -> ParsedInbound {
    ParsedInbound::Accept(InboundEvent {
        account_id: account_id.to_owned(),
        event_name: event_name.to_owned(),
        event_id,
        actor: actor.to_owned(),
        digest_json: digest.to_string(),
        reply_address: reply.to_string(),
    })
}

fn first_str<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| non_empty_str(value, key))
}

fn zoho_org_id(env: &Value) -> Option<String> {
    first_str(env, &["orgId", "org_id"])
        .map(str::to_owned)
        .or_else(|| {
            env.get("orgId")
                .and_then(Value::as_i64)
                .map(|id| id.to_string())
        })
}

#[cfg(test)]
mod tests {
    use afd_connector::Provider;
    use serde_json::json;

    use super::{ParsedInbound, REASON_SELF_LOOP, parse};
    use crate::handler::webhook::github::{self, Ingest, Policy};

    #[test]
    fn should_drop_self_authored_comment_events() {
        let marker = "Done! <!-- agentsfleet:turn:01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f -->";
        let cases = [
            (
                Provider::Linear,
                json!({ "organizationId": "o", "type": "Comment", "action": "create", "data": { "id": "1", "issueId": "i", "body": marker } }),
            ),
            (
                Provider::Jira,
                json!({ "cloudId": "c", "webhookEvent": "comment_created", "issue": { "key": "OPS-1" }, "comment": { "body": marker } }),
            ),
            (
                Provider::Zoho,
                json!({ "orgId": "9", "eventType": "Ticket_Thread_Add", "payload": { "ticketId": "t", "content": marker } }),
            ),
        ];
        for (provider, payload) in cases {
            assert!(matches!(
                parse(provider, &payload, b"{}"),
                ParsedInbound::SelfLoop { .. }
            ));
        }
        let gh = serde_json::to_vec(&json!({
            "action": "created", "repository": { "full_name": "acme/web" },
            "issue": { "number": 12, "title": "Fix" },
            "comment": { "id": 99, "body": marker, "user": { "login": "agentsfleet[bot]", "type": "Bot" } }
        })).unwrap_or_default();
        let classified = github::Delivery::read("issue_comment", &gh)
            .map(|d| d.classify(Policy::AppIngress, jiff::Timestamp::UNIX_EPOCH));
        assert!(matches!(classified, Ok(Ingest::Ignore(REASON_SELF_LOOP))));
    }

    #[test]
    fn should_drop_missing_or_unsupported_inbound_fields() {
        let drops = [
            (Provider::Slack, json!({})),
            (Provider::Linear, json!({})),
            (Provider::Linear, json!({ "organizationId": "o" })),
            (
                Provider::Linear,
                json!({ "organizationId": "o", "type": "Issue" }),
            ),
            (
                Provider::Linear,
                json!({ "organizationId": "o", "type": "Other", "data": {} }),
            ),
            (Provider::Jira, json!({})),
            (Provider::Jira, json!({ "cloudId": "c" })),
            (
                Provider::Jira,
                json!({ "cloudId": "c", "webhookEvent": "issue_created" }),
            ),
            (
                Provider::Jira,
                json!({ "cloudId": "c", "webhookEvent": "other", "issue": { "key": "K-1" } }),
            ),
            (Provider::Zoho, json!({})),
            (Provider::Zoho, json!({ "orgId": "1" })),
            (
                Provider::Zoho,
                json!({ "orgId": "1", "eventType": "Ticket_Add" }),
            ),
            (
                Provider::Zoho,
                json!({ "orgId": "1", "eventType": "Other", "payload": {} }),
            ),
        ];
        for (provider, payload) in drops {
            assert!(matches!(
                parse(provider, &payload, b"{}"),
                ParsedInbound::Drop(_)
            ));
        }
    }
}
