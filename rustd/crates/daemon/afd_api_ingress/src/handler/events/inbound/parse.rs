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
/// Maximum Zoho Desk events processed from a single batched webhook array
/// (bounds per-request fan-out amplification under the 1 MiB body limit).
pub(crate) const MAX_ZOHO_BATCH_ITEMS: usize = 64;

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
    query_account_id: Option<&str>,
    headers: &HeaderMap,
    body: &Bytes,
) -> Option<String> {
    let from_query = query_account_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    match provider {
        Provider::Jira => from_query
            .or_else(|| webhook::text(headers, "x-jira-cloud-id").map(str::to_owned))
            .or_else(|| {
                let raw: Value = serde_json::from_slice(body).ok()?;
                jira_cloud_id(&raw)
            }),
        Provider::Zoho => from_query
            .or_else(|| webhook::text(headers, "x-zoho-org-id").map(str::to_owned))
            .or_else(|| {
                let raw: Value = serde_json::from_slice(body).ok()?;
                zoho_org_id(&raw)
            }),
        _ => None,
    }
}

/// Parses one or more inbound events from a verified webhook payload.
///
/// Zoho Desk delivers coalesced batches as JSON arrays; every item up to
/// [`MAX_ZOHO_BATCH_ITEMS`] is parsed so later events in a batch are never
/// silently dropped behind a `200 OK`.
pub(super) fn parse_many(
    provider: Provider,
    env: &Value,
    raw: &[u8],
    fallback_account_id: Option<&str>,
) -> Vec<ParsedInbound> {
    if provider == Provider::Zoho
        && let Some(items) = env.as_array()
    {
        if items.is_empty() {
            return vec![ParsedInbound::Drop(REASON_UNREADABLE)];
        }
        if items.len() > MAX_ZOHO_BATCH_ITEMS {
            tracing::warn!(
                provider = provider.id(),
                total_items = items.len(),
                processed_items = MAX_ZOHO_BATCH_ITEMS,
                dropped_items = items.len().saturating_sub(MAX_ZOHO_BATCH_ITEMS),
                event = "webhook_batch_truncated"
            );
        }
        let base_id = afd_ingress::replay_id(raw);
        let single = items.len() == 1;
        return items
            .iter()
            .take(MAX_ZOHO_BATCH_ITEMS)
            .enumerate()
            .map(|(index, item)| {
                let event_id = if single {
                    base_id.clone()
                } else {
                    format!("{base_id}:{index}")
                };
                parse_zoho_item(item, event_id, fallback_account_id)
            })
            .collect();
    }
    vec![parse(provider, env, raw, fallback_account_id)]
}

pub(super) fn parse(
    provider: Provider,
    env: &Value,
    raw: &[u8],
    fallback_account_id: Option<&str>,
) -> ParsedInbound {
    match provider {
        Provider::Linear => parse_linear(env, raw),
        Provider::Jira => parse_jira(env, raw, fallback_account_id),
        Provider::Zoho => parse_zoho_item(
            zoho_item(env),
            afd_ingress::replay_id(raw),
            fallback_account_id,
        ),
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

fn parse_jira(env: &Value, raw: &[u8], fallback_account_id: Option<&str>) -> ParsedInbound {
    let Some(cloud) = jira_cloud_id(env).or_else(|| fallback_account_id.map(str::to_owned)) else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let Some(kind) = non_empty_str(env, "webhookEvent") else {
        return ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    };
    let Some((issue, key)) = env
        .get("issue")
        .and_then(|issue| non_empty_str(issue, "key").map(|key| (issue, key)))
    else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let event_id = afd_ingress::replay_id(raw);
    let reply = json!({ "issue_key": key, "cloud_id": cloud });
    match kind {
        "jira:issue_created" | "issue_created" => accept(
            &cloud,
            "issue_created",
            event_id,
            "jira-app",
            &jira_issue_digest(issue, key),
            &reply,
        ),
        "comment_created" | "jira:comment_created" => {
            let body = env
                .get("comment")
                .and_then(|c| non_empty_str(c, "body"))
                .unwrap_or_default();
            if contains_self_marker(body) {
                return ParsedInbound::SelfLoop { account_id: cloud };
            }
            let digest = json!({ "provider": "jira", "event": "comment_created", "issue_key": key, "body": body });
            accept(
                &cloud,
                "comment_created",
                event_id,
                "jira-app",
                &digest,
                &reply,
            )
        }
        _ => ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT),
    }
}

fn jira_issue_digest(issue: &Value, key: &str) -> Value {
    let fields = issue.get("fields");
    let summary = fields
        .and_then(|f| non_empty_str(f, "summary"))
        .unwrap_or_default();
    let description = fields
        .and_then(|f| non_empty_str(f, "description"))
        .unwrap_or_default();
    json!({
        "provider": "jira", "event": "issue_created", "issue_key": key,
        "summary": summary, "description": description,
    })
}

fn parse_zoho_item(
    item: &Value,
    event_id: String,
    fallback_account_id: Option<&str>,
) -> ParsedInbound {
    let Some(org) = zoho_org_id(item).or_else(|| fallback_account_id.map(str::to_owned)) else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let Some(kind) = non_empty_str(item, "eventType") else {
        return ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    };
    let Some(payload) = item.get("payload") else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    match kind {
        "Ticket_Add" => {
            let Some(ticket) = non_empty_str(payload, "id") else {
                return ParsedInbound::Drop(REASON_UNREADABLE);
            };
            let subject = non_empty_str(payload, "subject").unwrap_or_default();
            let description = non_empty_str(payload, "description").unwrap_or_default();
            accept(
                &org,
                "Ticket_Add",
                event_id,
                "zoho-app",
                &json!({ "provider": "zoho", "event": "Ticket_Add", "ticket_id": ticket, "subject": subject, "description": description }),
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

fn jira_cloud_id(env: &Value) -> Option<String> {
    first_str(env, &["cloudId", "cloud_id"])
        .map(str::to_owned)
        .or_else(|| {
            let self_url = env
                .get("issue")
                .and_then(|issue| non_empty_str(issue, "self"))?;
            let parsed = url::Url::parse(self_url).ok()?;
            let mut segments = parsed.path_segments()?;
            match (segments.next(), segments.next(), segments.next()) {
                (Some("ex"), Some("jira"), Some(id)) if !id.is_empty() => Some(id.to_owned()),
                _ => None,
            }
        })
}

fn zoho_item(env: &Value) -> &Value {
    env.as_array()
        .and_then(|items| items.first())
        .unwrap_or(env)
}

fn zoho_org_id(env: &Value) -> Option<String> {
    let item = zoho_item(env);
    first_str(item, &["orgId", "org_id"])
        .map(str::to_owned)
        .or_else(|| {
            item.get("orgId")
                .and_then(Value::as_i64)
                .map(|id| id.to_string())
        })
}
