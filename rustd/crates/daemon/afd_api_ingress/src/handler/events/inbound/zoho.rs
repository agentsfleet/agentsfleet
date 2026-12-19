//! Zoho Desk inbound webhook normalization and batch fan-out parsing.

use af_core::json::non_empty_str;
use serde_json::{Value, json};

use crate::handler::events::REASON_UNREADABLE;
use crate::handler::webhook;

use super::parse::{MAX_ZOHO_BATCH_ITEMS, ParsedInbound, accept, contains_self_marker, first_str};

pub(super) fn parse_batch(
    provider_id: &'static str,
    items: &[Value],
    raw: &[u8],
    fallback_account_id: Option<&str>,
) -> Vec<ParsedInbound> {
    if items.is_empty() {
        return vec![ParsedInbound::Drop(REASON_UNREADABLE)];
    }
    let total_items = items.len();
    if total_items > MAX_ZOHO_BATCH_ITEMS {
        let (provider, processed_items, dropped_items, event) = (
            provider_id,
            MAX_ZOHO_BATCH_ITEMS,
            total_items.saturating_sub(MAX_ZOHO_BATCH_ITEMS),
            &"webhook_batch_truncated",
        );
        tracing::warn!(provider, total_items, processed_items, dropped_items, event);
    }
    let base_id = afd_ingress::replay_id(raw);
    let single = total_items == 1;
    items
        .iter()
        .take(MAX_ZOHO_BATCH_ITEMS)
        .enumerate()
        .map(|(index, item)| {
            let event_id = if single {
                base_id.clone()
            } else {
                format!("{base_id}:{index}")
            };
            parse_item(item, event_id, fallback_account_id)
        })
        .collect()
}

pub(super) fn parse_item(
    item: &Value,
    event_id: String,
    fallback_account_id: Option<&str>,
) -> ParsedInbound {
    let Some(org) = org_id(item).or_else(|| fallback_account_id.map(str::to_owned)) else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let Some(kind) = non_empty_str(item, "eventType") else {
        return ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    };
    let Some(payload) = item.get("payload") else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    match kind {
        "Ticket_Add" => parse_ticket_add(&org, event_id, payload),
        "Ticket_Thread_Add" => parse_ticket_thread_add(&org, event_id, payload),
        _ => ParsedInbound::Drop(webhook::REASON_UNSUPPORTED_EVENT),
    }
}

fn parse_ticket_add(org: &str, event_id: String, payload: &Value) -> ParsedInbound {
    let Some(ticket) = non_empty_str(payload, "id") else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    let subject = non_empty_str(payload, "subject").unwrap_or_default();
    let description = non_empty_str(payload, "description").unwrap_or_default();
    accept(
        org,
        "Ticket_Add",
        event_id,
        "zoho-app",
        &json!({ "provider": "zoho", "event": "Ticket_Add", "ticket_id": ticket, "subject": subject, "description": description }),
        &json!({ "ticket_id": ticket, "org_id": org }),
    )
}

fn parse_ticket_thread_add(org: &str, event_id: String, payload: &Value) -> ParsedInbound {
    let content = first_str(payload, &["content", "plainText"]).unwrap_or_default();
    if contains_self_marker(content) {
        return ParsedInbound::SelfLoop {
            account_id: org.to_owned(),
        };
    }
    let Some(ticket) = first_str(payload, &["ticketId", "id"]) else {
        return ParsedInbound::Drop(REASON_UNREADABLE);
    };
    accept(
        org,
        "Ticket_Thread_Add",
        event_id,
        "zoho-app",
        &json!({ "provider": "zoho", "event": "Ticket_Thread_Add", "ticket_id": ticket, "content": content }),
        &json!({ "ticket_id": ticket, "org_id": org }),
    )
}

pub(super) fn first_item(env: &Value) -> &Value {
    env.as_array()
        .and_then(|items| items.first())
        .unwrap_or(env)
}

pub(super) fn org_id(env: &Value) -> Option<String> {
    let item = first_item(env);
    first_str(item, &["orgId", "org_id"])
        .map(str::to_owned)
        .or_else(|| {
            item.get("orgId")
                .and_then(Value::as_i64)
                .map(|id| id.to_string())
        })
}

#[cfg(test)]
mod tests {
    use super::{MAX_ZOHO_BATCH_ITEMS, parse_batch};

    #[test]
    fn zoho_batch_past_ceiling_truncates_and_warns() {
        let capture = af_core::test_util::trace::Capture::install();
        let items = vec![serde_json::json!({}); MAX_ZOHO_BATCH_ITEMS + 2];
        let parsed = parse_batch("zoho", &items, b"[]", None);
        assert_eq!(parsed.len(), MAX_ZOHO_BATCH_ITEMS);
        assert_eq!(
            capture
                .only("webhook_batch_truncated")
                .field("dropped_items"),
            Some("2")
        );
    }
}
