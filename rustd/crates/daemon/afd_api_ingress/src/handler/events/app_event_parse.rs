//! Pure payload parsing and anti-loop classification for Linear, Jira, and Zoho
//! Desk inbound application events (`M269_002` §1).

use af_core::json::non_empty_str;
use afd_connector::Provider;
use serde_json::{Value, json};

use super::REASON_UNREADABLE;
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

/// Parsed inbound application event ready for fan-out and reply stamping.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ParsedAppEvent {
    Accept(AppEvent),
    SelfLoop { account_id: String },
    Drop(&'static str),
}

/// Normalized inbound event for Linear, Jira, or Zoho Desk.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AppEvent {
    pub(crate) account_id: String,
    pub(crate) event_name: String,
    pub(crate) event_id: String,
    pub(crate) actor: String,
    pub(crate) digest_json: String,
    pub(crate) reply_address: String,
}

/// Parses a verified Linear, Jira, or Zoho webhook body into an [`AppEvent`].
#[must_use]
pub(crate) fn parse(provider: Provider, envelope: &Value, raw: &[u8]) -> ParsedAppEvent {
    match provider {
        Provider::Linear => parse_linear(envelope, raw),
        Provider::Jira => parse_jira(envelope, raw),
        Provider::Zoho => parse_zoho(envelope, raw),
        Provider::Slack | Provider::GitHub | Provider::NotionMcp | Provider::SentryMcp => {
            ParsedAppEvent::Drop(webhook::REASON_UNSUPPORTED_EVENT)
        }
    }
}

pub(crate) fn extract_zoho_org_id(envelope: &Value) -> Option<String> {
    non_empty_str(envelope, "orgId")
        .map(str::to_owned)
        .or_else(|| {
            envelope
                .get("orgId")
                .and_then(Value::as_i64)
                .map(|id| id.to_string())
        })
        .or_else(|| non_empty_str(envelope, "org_id").map(str::to_owned))
}

fn parse_linear(envelope: &Value, raw: &[u8]) -> ParsedAppEvent {
    let Some(org_id) = non_empty_str(envelope, "organizationId") else {
        return ParsedAppEvent::Drop(REASON_UNREADABLE);
    };
    let Some(kind) = non_empty_str(envelope, "type") else {
        return ParsedAppEvent::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    };
    let Some(data) = envelope.get("data") else {
        return ParsedAppEvent::Drop(REASON_UNREADABLE);
    };
    let action = non_empty_str(envelope, "action").unwrap_or("create");
    let event_id = non_empty_str(envelope, "webhookId")
        .map_or_else(|| afd_ingress::replay_id(raw), str::to_owned);

    match kind {
        "Issue" => parse_linear_issue(org_id, action, event_id, envelope, data),
        "Comment" => parse_linear_comment(org_id, action, event_id, envelope, data),
        _ => ParsedAppEvent::Drop(webhook::REASON_UNSUPPORTED_EVENT),
    }
}

fn parse_linear_issue(
    org_id: &str,
    action: &str,
    event_id: String,
    envelope: &Value,
    data: &Value,
) -> ParsedAppEvent {
    let Some(issue_id) = non_empty_str(data, "id") else {
        return ParsedAppEvent::Drop(REASON_UNREADABLE);
    };
    let digest = json!({
        "provider": "linear",
        "event": "Issue",
        "action": action,
        "issue_id": issue_id,
        "identifier": non_empty_str(data, "identifier").unwrap_or_default(),
        "title": non_empty_str(data, "title").unwrap_or_default(),
        "description": non_empty_str(data, "description").unwrap_or_default(),
        "url": non_empty_str(envelope, "url").unwrap_or_default(),
    });
    ParsedAppEvent::Accept(AppEvent {
        account_id: org_id.to_owned(),
        event_name: "Issue".to_owned(),
        event_id,
        actor: "linear-app".to_owned(),
        digest_json: digest.to_string(),
        reply_address: json!({ "issue_id": issue_id }).to_string(),
    })
}

fn parse_linear_comment(
    org_id: &str,
    action: &str,
    event_id: String,
    envelope: &Value,
    data: &Value,
) -> ParsedAppEvent {
    let body = non_empty_str(data, "body").unwrap_or_default();
    if contains_self_marker(body) {
        return ParsedAppEvent::SelfLoop {
            account_id: org_id.to_owned(),
        };
    }
    let Some(issue_id) = non_empty_str(data, "issueId") else {
        return ParsedAppEvent::Drop(REASON_UNREADABLE);
    };
    let digest = json!({
        "provider": "linear",
        "event": "Comment",
        "action": action,
        "issue_id": issue_id,
        "comment_id": non_empty_str(data, "id").unwrap_or_default(),
        "body": body,
        "url": non_empty_str(envelope, "url").unwrap_or_default(),
    });
    ParsedAppEvent::Accept(AppEvent {
        account_id: org_id.to_owned(),
        event_name: "Comment".to_owned(),
        event_id,
        actor: "linear-app".to_owned(),
        digest_json: digest.to_string(),
        reply_address: json!({ "issue_id": issue_id }).to_string(),
    })
}

fn parse_jira(envelope: &Value, raw: &[u8]) -> ParsedAppEvent {
    let Some(cloud_id) =
        non_empty_str(envelope, "cloudId").or_else(|| non_empty_str(envelope, "cloud_id"))
    else {
        return ParsedAppEvent::Drop(REASON_UNREADABLE);
    };
    let Some(webhook_event) = non_empty_str(envelope, "webhookEvent") else {
        return ParsedAppEvent::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    };
    let Some(issue) = envelope.get("issue") else {
        return ParsedAppEvent::Drop(REASON_UNREADABLE);
    };
    let Some(issue_key) = non_empty_str(issue, "key") else {
        return ParsedAppEvent::Drop(REASON_UNREADABLE);
    };
    let event_id = afd_ingress::replay_id(raw);
    match webhook_event {
        "jira:issue_created" | "issue_created" => {
            let fields = issue.get("fields");
            let digest = json!({
                "provider": "jira",
                "event": "issue_created",
                "issue_key": issue_key,
                "summary": fields.and_then(|f| non_empty_str(f, "summary")).unwrap_or_default(),
                "description": fields.and_then(|f| non_empty_str(f, "description")).unwrap_or_default(),
            });
            ParsedAppEvent::Accept(AppEvent {
                account_id: cloud_id.to_owned(),
                event_name: "issue_created".to_owned(),
                event_id,
                actor: "jira-app".to_owned(),
                digest_json: digest.to_string(),
                reply_address: json!({ "issue_key": issue_key, "cloud_id": cloud_id }).to_string(),
            })
        }
        "comment_created" | "jira:comment_created" => {
            let body = envelope
                .get("comment")
                .and_then(|c| non_empty_str(c, "body"))
                .unwrap_or_default();
            if contains_self_marker(body) {
                return ParsedAppEvent::SelfLoop {
                    account_id: cloud_id.to_owned(),
                };
            }
            let digest = json!({
                "provider": "jira",
                "event": "comment_created",
                "issue_key": issue_key,
                "body": body,
            });
            ParsedAppEvent::Accept(AppEvent {
                account_id: cloud_id.to_owned(),
                event_name: "comment_created".to_owned(),
                event_id,
                actor: "jira-app".to_owned(),
                digest_json: digest.to_string(),
                reply_address: json!({ "issue_key": issue_key, "cloud_id": cloud_id }).to_string(),
            })
        }
        _ => ParsedAppEvent::Drop(webhook::REASON_UNSUPPORTED_EVENT),
    }
}

fn parse_zoho(envelope: &Value, raw: &[u8]) -> ParsedAppEvent {
    let Some(org_id) = extract_zoho_org_id(envelope) else {
        return ParsedAppEvent::Drop(REASON_UNREADABLE);
    };
    let Some(event_type) = non_empty_str(envelope, "eventType") else {
        return ParsedAppEvent::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    };
    let Some(payload) = envelope.get("payload") else {
        return ParsedAppEvent::Drop(REASON_UNREADABLE);
    };
    let event_id = afd_ingress::replay_id(raw);
    match event_type {
        "Ticket_Add" => {
            let Some(ticket_id) = non_empty_str(payload, "id") else {
                return ParsedAppEvent::Drop(REASON_UNREADABLE);
            };
            let digest = json!({
                "provider": "zoho",
                "event": "Ticket_Add",
                "ticket_id": ticket_id,
                "subject": non_empty_str(payload, "subject").unwrap_or_default(),
                "description": non_empty_str(payload, "description").unwrap_or_default(),
            });
            ParsedAppEvent::Accept(AppEvent {
                account_id: org_id.clone(),
                event_name: "Ticket_Add".to_owned(),
                event_id,
                actor: "zoho-app".to_owned(),
                digest_json: digest.to_string(),
                reply_address: json!({ "ticket_id": ticket_id, "org_id": org_id }).to_string(),
            })
        }
        "Ticket_Thread_Add" => {
            let content = non_empty_str(payload, "content")
                .or_else(|| non_empty_str(payload, "plainText"))
                .unwrap_or_default();
            if contains_self_marker(content) {
                return ParsedAppEvent::SelfLoop { account_id: org_id };
            }
            let Some(ticket_id) =
                non_empty_str(payload, "ticketId").or_else(|| non_empty_str(payload, "id"))
            else {
                return ParsedAppEvent::Drop(REASON_UNREADABLE);
            };
            let digest = json!({
                "provider": "zoho",
                "event": "Ticket_Thread_Add",
                "ticket_id": ticket_id,
                "content": content,
            });
            ParsedAppEvent::Accept(AppEvent {
                account_id: org_id.clone(),
                event_name: "Ticket_Thread_Add".to_owned(),
                event_id,
                actor: "zoho-app".to_owned(),
                digest_json: digest.to_string(),
                reply_address: json!({ "ticket_id": ticket_id, "org_id": org_id }).to_string(),
            })
        }
        _ => ParsedAppEvent::Drop(webhook::REASON_UNSUPPORTED_EVENT),
    }
}

#[cfg(test)]
#[path = "app_event_parse_tests.rs"]
mod tests;
