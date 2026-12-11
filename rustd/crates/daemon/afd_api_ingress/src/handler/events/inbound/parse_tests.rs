//! A reply follows the issue or ticket named in the originating event.

use afd_connector::Provider;
use serde_json::{Value, json};

use super::parse::{ParsedInbound, parse};
use crate::handler::events::REASON_UNREADABLE;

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
        let ParsedInbound::Accept(accepted) = parse(provider, &payload, &raw) else {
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
            parse(provider, &event, b"event"),
            ParsedInbound::Drop(REASON_UNREADABLE)
        );
    }
}
