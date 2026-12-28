//! What a steer's body is allowed to be, and how a failed steer is answered.
//!
//! The write decides whether the bytes a client sent are a message at all
//! before any datastore is reached, so it is proven here;
//! `fleet_messages_steer.rs` proves the refusal survives the layer stack.

#![expect(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use af_observability::metrics::label::fleet::SteerPlaced;
use af_validate::{TEXT_MAX_CHARS, TEXT_TOO_LONG};
use af_wire::turn::SteerDisposition;
use afd_turns::view::disposition::Placed;
use axum::body::Bytes;
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;
use serde_json::{Value, json};

use af_core::id::Uuid7;
use afd_auth::principal::{Person, PersonCredential, Subject};
use afd_auth::scope::ScopeSet;

use super::input::{
    DETAIL_MESSAGE_EMPTY, DETAIL_MESSAGE_NUL, DETAIL_MULTIPART_UPLOAD_IDS,
    DETAIL_UPLOAD_IDS_INVALID, read_multipart_request, read_steer,
};
use super::{accepted, actor_for, counted, refuse_steer};
use crate::handler::Refusal;

const TENANT: &str = "01924f4e-0000-7000-8000-00000000a0a1";
const EVENT: &str = "0190d5c2-7e1a-7000-8000-00000000e002";
const RUN: &str = "0190d5c2-7e1a-7000-8000-00000000e001";
const HUMAN: &str = "user_2steerer";

fn person(credential: PersonCredential) -> Person {
    Person::new(
        credential,
        Uuid7::parse(TENANT).expect("a canonical tenant id"),
        Subject::new(HUMAN).expect("a non-blank subject"),
        ScopeSet::EMPTY,
    )
}

/// A steer from a browser session, a terminal credential or an AI app the
/// person let in names its human, so it joins a live run as theirs; a tenant
/// api-key names the machine, because a key is automation even though
/// a person created it.
#[test]
fn a_steer_is_attributed_to_a_person_only_when_one_sent_it() {
    let human = afd_turns::view::steer_actor(HUMAN);
    let session = person(PersonCredential::SessionToken {
        workspace_scope: None,
    });
    assert_eq!(actor_for(&session), human);
    assert_eq!(actor_for(&person(PersonCredential::CliSession)), human);
    let app = person(PersonCredential::McpGrant {
        granted: ScopeSet::EMPTY,
    });
    assert_eq!(actor_for(&app), human);
    assert_eq!(
        actor_for(&person(PersonCredential::TenantApiKey)),
        afd_turns::view::ACTOR_MACHINE
    );
}

/// Only a reused operation id is answered as a 409 naming the id's state; every
/// other steer failure keeps the status its plane decided.
///
/// The claim is that the two arms stay apart: a datastore outage rendered as
/// "admitted" would tell a caller to stop retrying a message that never landed.
#[test]
fn only_a_reused_id_is_answered_as_admitted() {
    for (label, error) in afd_turns::view::error::one_of_each_kind() {
        let conflict = error.is_operation_conflict();
        let status = refuse_steer(error).into_response().status();
        assert_eq!(
            status == StatusCode::CONFLICT,
            conflict,
            "{label} answered {status}"
        );
    }
}

/// A body this daemon cannot read is refused.
#[test]
fn should_refuse_a_body_that_is_not_a_message() {
    for body in [
        "",
        "{",
        "null",
        "[]",
        r#""hello""#,
        "{}",
        r#"{"message":null}"#,
        r#"{"message":7}"#,
    ] {
        assert!(
            read_steer(&Bytes::from(body.as_bytes().to_vec())).is_err(),
            "{body} is not a steer this surface accepts"
        );
    }
}

/// The parsed 400 problem+json body a refusal answers with.
async fn problem_body(refusal: Refusal) -> Value {
    let response = refusal.into_response();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("the refusal body");
    serde_json::from_slice(&body).expect("a problem body")
}

/// The `detail` a refusal answers with.
async fn detail(refusal: Refusal) -> String {
    problem_body(refusal)
        .await
        .get("detail")
        .and_then(Value::as_str)
        .expect("a detail")
        .to_owned()
}

/// A steer body carrying `message`.
fn steer_body(message: &str) -> Bytes {
    Bytes::from(serde_json::to_vec(&json!({ "message": message })).expect("a steer body"))
}

/// An escaped message is a message, not a malformed body.
///
/// The regression this file exists for on the write side. `serde` hands back
/// `Cow::Owned` for any string carrying an escape, so a reader that accepted
/// only a borrow would refuse a newline, a quote and an emoji — which is most
/// of what a person types into a chat box.
#[test]
fn should_read_a_message_that_carries_escapes() {
    let body = Bytes::from_static(br#"{"message":"line one\nline \"two\"\tand \u2728 done"}"#);
    assert_eq!(
        read_steer(&body).unwrap().0.message,
        "line one\nline \"two\"\tand \u{2728} done",
    );
}

/// The length bound is on the DECODED characters, not on what a client sent.
///
/// A message of newlines doubles in the encoded form: bounding the escaped
/// bytes would refuse a message half the documented size, and the runner reads
/// the decoded text.
#[test]
fn should_bound_the_decoded_characters_and_not_the_escaped_bytes() {
    let escaped = format!(r#"{{"message":"{}"}}"#, r"\n".repeat(TEXT_MAX_CHARS));
    let body = Bytes::from(escaped.into_bytes());
    let (read, upload_ids) =
        read_steer(&body).expect("a message of newlines is under the bound once decoded");
    assert_eq!(read.message.chars().count(), TEXT_MAX_CHARS);
    assert_eq!(upload_ids, Vec::<Uuid7>::new());
}

/// A message at the character ceiling is admitted, while empty, NUL-bearing and
/// over-ceiling steers are refused with the exact detail sentence naming each
/// defect.
#[tokio::test]
async fn should_refuse_invalid_steer_messages_with_their_detail() {
    let at_the_ceiling = "é".repeat(TEXT_MAX_CHARS);
    let ceiling_body = steer_body(&at_the_ceiling);
    let (read, _) =
        read_steer(&ceiling_body).expect("the documented ceiling is a message this surface takes");
    assert_eq!(read.message.chars().count(), TEXT_MAX_CHARS);

    let one_past = format!("{at_the_ceiling}é");
    for (label, body, expected) in [
        (
            "empty message",
            Bytes::from_static(br#"{"message":""}"#),
            DETAIL_MESSAGE_EMPTY,
        ),
        (
            "NUL character",
            steer_body("before\0after"),
            DETAIL_MESSAGE_NUL,
        ),
        (
            "one character past ceiling",
            steer_body(&one_past),
            TEXT_TOO_LONG,
        ),
    ] {
        let refusal = read_steer(&body).unwrap_err();
        let said = detail(refusal).await;
        assert_eq!(said, expected, "{label}");
        if expected == TEXT_TOO_LONG {
            assert!(said.contains("1,048,576"), "{said}");
        }
    }
}

/// A fleet that takes no work answers 409 `UZ-AGT-012` naming its status.
#[tokio::test]
async fn an_archived_fleet_refusal_names_its_status() {
    let response = super::not_runnable(afd_state::FleetStatus::Archived).into_response();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("the refusal body");
    let rendered = String::from_utf8(body.to_vec()).expect("a JSON body");
    assert!(rendered.contains("UZ-AGT-012"), "{rendered}");
    assert!(
        rendered.contains(r#""current_state":"archived""#),
        "{rendered}"
    );
}

/// The 202 body of an accepted steer, read back as the client reads it.
async fn accepted_body(
    turn_id: &str,
    replayed: bool,
    disposition: SteerDisposition,
    joined: Option<&str>,
) -> Result<Value, Box<dyn std::error::Error>> {
    let placed = Placed {
        disposition,
        folded_into_turn_id: joined.map(str::to_owned),
    };
    let response: Response = accepted(turn_id.to_owned(), replayed, placed);
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// The 202 names where the message went, whether it was replayed, and the run
/// a fold joined; a send that joins no run carries no `folded_into_turn_id`.
#[tokio::test]
async fn the_accepted_body_names_where_the_message_went() -> Result<(), Box<dyn std::error::Error>>
{
    for (replayed, disposition, joined, expected) in [
        (
            false,
            SteerDisposition::Folded,
            Some(RUN),
            json!({
                "status": "accepted",
                "turn_id": EVENT,
                "replayed": false,
                "disposition": "folded",
                "folded_into_turn_id": RUN,
            }),
        ),
        (
            false,
            SteerDisposition::Started,
            None,
            json!({
                "status": "accepted",
                "turn_id": EVENT,
                "replayed": false,
                "disposition": "started",
            }),
        ),
        (
            false,
            SteerDisposition::Queued,
            None,
            json!({
                "status": "accepted",
                "turn_id": EVENT,
                "replayed": false,
                "disposition": "queued",
            }),
        ),
        (
            true,
            SteerDisposition::Folded,
            Some(RUN),
            json!({
                "status": "accepted",
                "turn_id": EVENT,
                "replayed": true,
                "disposition": "folded",
                "folded_into_turn_id": RUN,
            }),
        ),
    ] {
        assert_eq!(
            accepted_body(EVENT, replayed, disposition, joined).await?,
            expected
        );
    }
    Ok(())
}

/// A message is counted once, where this call placed it; a repeat of it is
/// answered without a second tick.
#[test]
fn only_a_newly_admitted_message_is_counted() {
    for (disposition, placed) in [
        (SteerDisposition::Started, SteerPlaced::Started),
        (SteerDisposition::Folded, SteerPlaced::Folded),
        (SteerDisposition::Queued, SteerPlaced::Queued),
    ] {
        assert_eq!(counted(false, disposition), Some(placed));
        assert_eq!(counted(true, disposition), None, "{disposition:?}");
    }
}

#[tokio::test]
async fn multipart_request_allows_empty_text_and_requires_uuidv7_operation_id() {
    let valid = br#"{"message":"","operation_id":"019a0000-0000-7000-8000-000000000001"}"#;
    let (msg, op, source) = read_multipart_request(valid).expect("valid multipart request");
    assert_eq!(msg, "");
    assert!(source.is_none());
    let addressed = br#"{"message":"","operation_id":"019a0000-0000-7000-8000-000000000001","reply_to_fleet_id":"019a0000-0000-7000-8000-000000000002"}"#;
    let (_, _, source) = read_multipart_request(addressed).expect("addressed file upload");
    assert_eq!(
        source.as_deref(),
        Some("019a0000-0000-7000-8000-000000000002")
    );
    assert_eq!(op.as_str(), "019a0000-0000-7000-8000-000000000001");

    for invalid in [
        &b""[..],
        br#"{"message":"hi"}"#,
        br#"{"message":"hi","operation_id":"not-a-uuidv7"}"#,
    ] {
        drop(read_multipart_request(invalid).expect_err("invalid multipart request"));
    }

    let with_upload_ids = br#"{"message":"","operation_id":"019a0000-0000-7000-8000-000000000001","upload_ids":["019a0000-0000-7000-8000-000000000002"]}"#;
    let refusal =
        read_multipart_request(with_upload_ids).expect_err("multipart request rejects upload_ids");
    let problem = problem_body(refusal).await;
    assert_eq!(
        problem.get("error_code").and_then(Value::as_str),
        Some("UZ-REQ-001"),
    );
    assert_eq!(
        problem.get("detail").and_then(Value::as_str),
        Some(DETAIL_MULTIPART_UPLOAD_IDS),
    );
}

#[tokio::test]
async fn json_steer_accepts_upload_ids_including_with_empty_message_and_refuses_bad_ids() {
    let upload = "019a0000-0000-7000-8000-000000000009";
    let empty_caption = Bytes::from(
        serde_json::to_vec(&json!({ "message": "", "upload_ids": [upload] }))
            .expect("upload_ids steer"),
    );
    let (parsed, ids) = read_steer(&empty_caption).expect("empty caption with upload_ids");
    assert_eq!(parsed.message, "");
    assert_eq!(ids.len(), 1);
    assert_eq!(ids.first().map(Uuid7::as_str), Some(upload));

    let bad = Bytes::from_static(br#"{"message":"retry","upload_ids":["not-a-uuidv7"]}"#);
    let refusal = read_steer(&bad).unwrap_err();
    assert_eq!(detail(refusal).await, DETAIL_UPLOAD_IDS_INVALID);
}
