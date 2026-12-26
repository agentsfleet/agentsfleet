use super::*;
use afd_db::test_util::mint_id;

/// The verdict a real response earns, through both halves of the split.
fn verdict(status: u16, payload: &str) -> Verdict {
    classify(status, payload).unwrap_or_else(|(_event, verdict)| verdict)
}

/// A job carrying `address`, with every other field well formed.
fn job(address: &str) -> Outgoing {
    Outgoing {
        provider: Provider::Slack.id().to_owned(),
        destination: address.to_owned(),
        tenant_id: mint_id(),
        workspace_id: mint_id(),
        fleet_id: mint_id(),
        turn_id: mint_id(),
        answer: "the answer".to_owned(),
    }
}

#[test]
fn test_only_a_200_that_slack_accepted_is_delivered() {
    assert_eq!(
        verdict(200, r#"{"ok":true,"ts":"1700000000.000100"}"#),
        Verdict::Delivered
    );
}

/// The case a status check alone gets wrong: Slack refuses at the
/// application layer with a 200.
#[test]
fn test_a_200_carrying_ok_false_is_permanent() {
    assert_eq!(
        verdict(200, r#"{"ok":false,"error":"channel_not_found"}"#),
        Verdict::Permanent,
        "a deleted channel refuses identically on every retry"
    );
}

#[test]
fn test_a_200_carrying_transient_slack_error_is_retryable() {
    for code in ["ratelimited", "service_unavailable", "internal_error"] {
        let body = format!(r#"{{"ok":false,"error":"{code}"}}"#);
        assert_eq!(verdict(200, &body), Verdict::Retryable, "{code}");
    }
}

/// A 200 that is not a Slack answer at all — a proxy's error page, a
/// captive portal. Not acceptance.
#[test]
fn test_a_200_that_is_not_slack_json_is_not_delivered() {
    for payload in ["", "not json", "[]", r#"{"ok":"true"}"#, "{}"] {
        assert_ne!(
            verdict(200, payload),
            Verdict::Delivered,
            "`{payload}` is not Slack saying it accepted the message"
        );
    }
}

#[test]
fn test_a_rate_limit_and_a_server_error_are_retryable() {
    for status in [429, 500, 502, 503] {
        assert_eq!(
            verdict(status, ""),
            Verdict::Retryable,
            "{status} is Slack asking for the message again later"
        );
    }
}

#[test]
fn test_other_client_errors_are_permanent() {
    for status in [400, 401, 403, 404] {
        assert_eq!(
            verdict(status, ""),
            Verdict::Permanent,
            "{status} will not change on a retry"
        );
    }
}

/// Every shape that names nowhere to post. Present-and-empty is in here
/// deliberately: it is the one a bare presence check would let through, and
/// it would be found at the vendor, a request later.
const UNPOSTABLE: [&str; 9] = [
    r#"{"channel_id":"","thread_ts":"1700000000.000100"}"#,
    r#"{"channel_id":"C123","thread_ts":""}"#,
    r#"{"channel_id":"C123"}"#,
    r#"{"thread_ts":"1700000000.000100"}"#,
    r#"{"channel_id":42,"thread_ts":"1700000000.000100"}"#,
    r#"{"channel_id":null,"thread_ts":"1700000000.000100"}"#,
    r#"{"channel_id":"C123","reply_thread_ts":"1700000000.000100"}"#,
    "{}",
    "not json",
];

/// An address naming nowhere is a permanent verdict, and it
/// is reached from the job alone: nothing has been read or requested.
#[test]
fn unreadable_address_is_permanent_without_a_request() {
    for stored in UNPOSTABLE {
        assert!(
            matches!(destination(&job(stored)), Err(Verdict::Permanent)),
            "`{stored}` must be refused before any request is built"
        );
    }
}

/// The answer is model output, so the body has to carry whatever a run
/// produced — through `serde`, never through interpolation.
#[test]
fn test_the_body_escapes_an_answer_carrying_json_punctuation() {
    let answer = "she said \"yes\"\nand {\"ok\": false}";
    let marker = AnswerMarker {
        fleet_id: "0199a0b0-0000-7000-8000-000000000002".to_owned(),
        turn_id: "0199a0b0-0000-7000-8000-000000000003".to_owned(),
        part: None,
        chunk: None,
    };
    let round_tripped: Option<serde_json::Value> = serde_json::to_vec(&Message {
        channel: "C123",
        thread_ts: Some("1700000000.000100"),
        text: answer,
        metadata: marker.metadata(),
    })
    .ok()
    .and_then(|body| serde_json::from_slice(&body).ok());

    assert_eq!(
        round_tripped
            .as_ref()
            .and_then(|message| message.get("text"))
            .and_then(serde_json::Value::as_str),
        Some(answer),
        "what serde wrote, serde reads back whole"
    );
}

/// Every post carries the answer's marker as Slack message metadata, so a
/// repeat attempt can find this answer in the thread and post nothing.
#[test]
fn every_post_carries_its_answer_marker() {
    let marker = AnswerMarker {
        fleet_id: "0199a0b0-0000-7000-8000-000000000002".to_owned(),
        turn_id: "0199a0b0-0000-7000-8000-000000000003".to_owned(),
        part: None,
        chunk: None,
    };
    let body: Option<serde_json::Value> = serde_json::to_vec(&Message {
        channel: "C123",
        thread_ts: Some("1700000000.000100"),
        text: "the answer",
        metadata: marker.metadata(),
    })
    .ok()
    .and_then(|body| serde_json::from_slice(&body).ok());
    let metadata = body.as_ref().and_then(|body| body.get("metadata"));

    assert_eq!(
        metadata
            .and_then(|metadata| metadata.get("event_type"))
            .and_then(serde_json::Value::as_str),
        Some(afd_app::slack::ANSWER_EVENT_TYPE)
    );
    let payload = metadata.and_then(|metadata| metadata.get("event_payload"));
    for (field, expected) in [
        ("fleet_id", marker.fleet_id.as_str()),
        ("turn_id", marker.turn_id.as_str()),
    ] {
        assert_eq!(
            payload
                .and_then(|payload| payload.get(field))
                .and_then(serde_json::Value::as_str),
            Some(expected),
            "{field}"
        );
    }
}

#[tokio::test]
async fn slack_restriction_check_retries_on_unreachable_datastore() {
    let outgoing = job("C123");
    assert_eq!(
        restriction::check_unrestricted(None, &outgoing).await,
        Ok(())
    );
    let dead_env = af_core::env::MapEnv::from_pairs([
        (
            afd_db::config::DbRole::Api.url_knob(),
            "postgres://127.0.0.1:1/none",
        ),
        ("DB_ACQUIRE_TIMEOUT_MS", "50"),
    ]);
    let pool = afd_db::config::PoolConfig::resolve(&dead_env, afd_db::config::DbRole::Api)
        .unwrap_or_else(|_| unreachable!("valid pool config"));
    let dead = afd_db::Db::unreachable(&pool);
    assert_eq!(
        restriction::check_unrestricted(Some(&dead), &outgoing).await,
        Err(Verdict::Retryable)
    );
}
