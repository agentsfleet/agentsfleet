//! A reply follows the issue or ticket named in the originating event.

use afd_app::Provider;
use serde_json::{Value, json};

use super::parse::{ParsedInbound, REASON_SELF_LOOP, parse, parse_many};
use crate::handler::events::REASON_UNREADABLE;
use crate::handler::webhook::github::{self, Ingest, Policy};

#[test]
fn provider_events_retain_their_account_and_reply_destination()
-> Result<(), Box<dyn std::error::Error>> {
    let issue = json!({"issue_id":"doc-7"});
    let jira = json!({"issue_key":"DOC-7","cloud_id":"team"});
    let zoho = json!({"ticket_id":"7","org_id":"42"});
    for (provider, payload, account, event, address) in [
        (
            Provider::Linear,
            json!({"organizationId":"team","type":"Issue","data":{"id":"doc-7","title":"Docs"}}),
            "team",
            "Issue",
            &issue,
        ),
        (
            Provider::Linear,
            json!({"organizationId":"team","type":"Comment","data":{"issueId":"doc-7","body":"Done"}}),
            "team",
            "Comment",
            &issue,
        ),
        (
            Provider::Jira,
            json!({"cloudId":"team","webhookEvent":"jira:issue_created","issue":{"key":"DOC-7"}}),
            "team",
            "issue_created",
            &jira,
        ),
        (
            Provider::Jira,
            json!({"cloud_id":"team","webhookEvent":"comment_created","issue":{"key":"DOC-7"},"comment":{"body":"Done"}}),
            "team",
            "comment_created",
            &jira,
        ),
        (
            Provider::Zoho,
            json!({"orgId":42,"eventType":"Ticket_Add","payload":{"id":"7","subject":"Docs"}}),
            "42",
            "Ticket_Add",
            &zoho,
        ),
        (
            Provider::Zoho,
            json!({"org_id":"42","eventType":"Ticket_Thread_Add","payload":{"ticketId":"7","plainText":"Done"}}),
            "42",
            "Ticket_Thread_Add",
            &zoho,
        ),
    ] {
        let raw = serde_json::to_vec(&payload)?;
        let ParsedInbound::Accept(accepted) = parse(provider, &payload, &raw, None) else {
            return Err(format!("expected {event} to be accepted").into());
        };
        assert_eq!(accepted.account_id, account);
        assert_eq!(accepted.event_name, event);
        let destination: Value = serde_json::from_str(&accepted.reply_address)?;
        assert_eq!(&destination, address);
        assert_eq!(accepted.event_id, afd_ingress::replay_id(&raw));
        let digest: Value = serde_json::from_str(&accepted.digest_json)?;
        assert_eq!(digest.get("event"), Some(&json!(event)));
    }
    Ok(())
}

#[test]
fn incomplete_provider_events_have_no_reply_destination() {
    for (provider, event) in [
        (
            Provider::Linear,
            json!({"organizationId":"team","type":"Issue","data":{}}),
        ),
        (
            Provider::Linear,
            json!({"organizationId":"team","type":"Comment","data":{}}),
        ),
        (
            Provider::Jira,
            json!({"cloudId":"team","webhookEvent":"issue_created","issue":{}}),
        ),
        (
            Provider::Zoho,
            json!({"orgId":"42","eventType":"Ticket_Add","payload":{}}),
        ),
        (
            Provider::Zoho,
            json!({"orgId":"42","eventType":"Ticket_Thread_Add","payload":{}}),
        ),
    ] {
        assert_eq!(
            parse(provider, &event, b"event", None),
            ParsedInbound::Drop(REASON_UNREADABLE)
        );
    }
}

#[test]
fn zoho_array_and_jira_self_or_query_account_ids_parse() -> Result<(), Box<dyn std::error::Error>> {
    let zoho_batch = json!([{"orgId": 42, "eventType": "Ticket_Add", "payload": {"id": "7", "subject": "Docs"}}]);
    let raw_zoho = serde_json::to_vec(&zoho_batch)?;
    let ParsedInbound::Accept(zoho) = parse(Provider::Zoho, &zoho_batch, &raw_zoho, None) else {
        return Err("expected Zoho array payload to parse".into());
    };
    assert_eq!(zoho.account_id, "42");
    assert_eq!(zoho.event_name, "Ticket_Add");

    let jira_via_self = json!({
        "webhookEvent": "jira:issue_created",
        "issue": {
            "key": "OPS-1",
            "self": "https://api.atlassian.com/ex/jira/cloud-99/rest/api/3/issue/10001"
        }
    });
    let raw_self = serde_json::to_vec(&jira_via_self)?;
    let ParsedInbound::Accept(jira_self) = parse(Provider::Jira, &jira_via_self, &raw_self, None)
    else {
        return Err("expected Jira issue.self cloudId to parse".into());
    };
    assert_eq!(jira_self.account_id, "cloud-99");

    let jira_via_query = json!({
        "webhookEvent": "jira:issue_created",
        "issue": { "key": "OPS-2" }
    });
    let raw_query = serde_json::to_vec(&jira_via_query)?;
    let ParsedInbound::Accept(jira_query) = parse(
        Provider::Jira,
        &jira_via_query,
        &raw_query,
        Some("cloud-77"),
    ) else {
        return Err("expected Jira query fallback cloudId to parse".into());
    };
    assert_eq!(jira_query.account_id, "cloud-77");
    Ok(())
}

#[test]
fn zoho_multi_event_batch_parses_every_item() -> Result<(), Box<dyn std::error::Error>> {
    let marker = "Done <!-- agentsfleet:turn:01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f -->";
    let batch = json!([
        {"orgId": 42, "eventType": "Ticket_Thread_Add", "payload": {"ticketId": "7", "content": marker}},
        {"orgId": 42, "eventType": "Ticket_Add", "payload": {"id": "8", "subject": "Urgent"}},
        {"orgId": 42, "eventType": "Ticket_Thread_Add", "payload": {"ticketId": "9", "plainText": "Help"}}
    ]);
    let raw = serde_json::to_vec(&batch)?;
    let parsed = parse_many(Provider::Zoho, &batch, &raw, None);
    let [
        ParsedInbound::SelfLoop { .. },
        ParsedInbound::Accept(first),
        ParsedInbound::Accept(second),
    ] = parsed.as_slice()
    else {
        return Err("expected self-loop item 0 followed by two accepted items".into());
    };
    assert_ne!(first.event_id, second.event_id);
    assert_eq!(first.event_name, "Ticket_Add");
    assert_eq!(second.event_name, "Ticket_Thread_Add");

    assert_eq!(
        parse_many(Provider::Zoho, &json!([]), b"[]", None),
        vec![ParsedInbound::Drop(REASON_UNREADABLE)]
    );
    let single = json!([{"orgId": 42, "eventType": "Ticket_Add", "payload": {"id": "77", "subject": "One"}}]);
    let raw_single = serde_json::to_vec(&single)?;
    let parsed_single = parse_many(Provider::Zoho, &single, &raw_single, None);
    let [ParsedInbound::Accept(only)] = parsed_single.as_slice() else {
        return Err("expected single-item Zoho batch to produce one accepted event".into());
    };
    assert_eq!(only.event_id, afd_ingress::replay_id(&raw_single));
    Ok(())
}

/// A busy desk's batch: every ticket becomes an event, the last one too.
#[test]
fn a_large_zoho_batch_yields_every_event() {
    let tickets: Vec<Value> = (1..=500)
        .map(
            |id| json!({"orgId": 42, "eventType": "Ticket_Add", "payload": {"id": id.to_string()}}),
        )
        .collect();

    let parsed = parse_many(Provider::Zoho, &Value::Array(tickets), b"[]", None);

    assert_eq!(parsed.len(), 500);
    assert!(
        matches!(parsed.last(), Some(ParsedInbound::Accept(event))
            if event.reply_address.contains("500")),
        "{:?}",
        parsed.last()
    );
}

#[test]
fn spoofed_jira_self_urls_do_not_yield_cloud_id() {
    for bad_self in [
        "https://evil.example/?q=/ex/jira/spoof-1/rest",
        "https://api.atlassian.com/other/ex/jira/spoof-2/rest",
        "not-a-url/ex/jira/spoof-3/rest",
    ] {
        let payload = json!({
            "webhookEvent": "jira:issue_created",
            "issue": { "key": "OPS-9", "self": bad_self }
        });
        assert_eq!(
            parse(Provider::Jira, &payload, b"{}", None),
            ParsedInbound::Drop(REASON_UNREADABLE),
            "{bad_self}"
        );
    }
}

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
            parse(provider, &payload, b"{}", None),
            ParsedInbound::SelfLoop { .. }
        ));
    }
    let gh = serde_json::to_vec(&json!({
        "action": "created", "repository": { "full_name": "acme/web" },
        "issue": { "number": 12, "title": "Fix" },
        "comment": { "id": 99, "body": marker, "user": { "login": "agentsfleet[bot]", "type": "Bot" } }
    }))
    .unwrap_or_default();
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
            parse(provider, &payload, b"{}", None),
            ParsedInbound::Drop(_)
        ));
    }
}

#[test]
fn linear_oversized_webhook_id_is_deterministically_hashed()
-> Result<(), Box<dyn std::error::Error>> {
    let short_id = "wh_01920000";
    let short_payload = json!({
        "organizationId": "team",
        "type": "Issue",
        "webhookId": short_id,
        "data": { "id": "doc-7", "title": "Docs" }
    });
    let short_raw = serde_json::to_vec(&short_payload)?;
    let ParsedInbound::Accept(short_event) =
        parse(Provider::Linear, &short_payload, &short_raw, None)
    else {
        return Err("expected short webhookId to be accepted".into());
    };
    assert_eq!(short_event.event_id, short_id);

    let long_id = "w".repeat(3_000);
    let long_payload = json!({
        "organizationId": "team",
        "type": "Issue",
        "webhookId": long_id,
        "data": { "id": "doc-7", "title": "Docs" }
    });
    let long_raw = serde_json::to_vec(&long_payload)?;
    let ParsedInbound::Accept(long_event) = parse(Provider::Linear, &long_payload, &long_raw, None)
    else {
        return Err("expected oversized webhookId to be accepted".into());
    };
    assert_eq!(long_event.event_id.len(), 64);
    assert_eq!(
        long_event.event_id,
        afd_ingress::replay_id(long_id.as_bytes())
    );
    Ok(())
}
