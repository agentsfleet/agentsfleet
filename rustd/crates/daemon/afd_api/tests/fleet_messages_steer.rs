//! What a steer's BODY must be, before the thread will carry it.
//!
//! Split from `fleet_messages_input.rs` at the length cap, along the seam that
//! file already had: it proves the values a READ is asked for — a page size, a
//! continuation token — and this proves the values a WRITE carries. Both share
//! the harness router and the two answers the sibling's header describes, a 400
//! for a request that could never name a row and a 503 for one that reached the
//! store.
//!
//! The parsing itself is unit-tested beside the code, in
//! `handler/fleet/message_steer/tests.rs`. What this adds is that the refusal
//! survives the whole layer stack and arrives as the envelope and status a
//! client branches on.

use crate::harness;
use crate::harness::{code_of, field_of};

use af_core::error_code;
use afd_auth::scope::{Scope, ScopeSet};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use http::{Method, StatusCode};

use self::harness::{Fleet, OWNED_WORKSPACE};

/// A tenant api-key, shaped as the authenticator classifies one.
const TENANT_KEY: &str = "agt_tdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef";

/// The subject the fixture credential resolves to.
const SUBJECT: &str = "user_2messages";

/// A well-formed fleet identifier the fixture addresses.
const FLEET: &str = "01924f4e-0000-7000-8000-00000000fee7";

/// The rung the steer takes.
const FLEET_WRITE: ScopeSet = ScopeSet::from_scopes(&[Scope::FleetWrite]);

/// The longest message a steer may carry, in characters.
///
/// `af_validate::TEXT_MAX_CHARS`, mirrored: a suite that imported it could not
/// tell a bound that moved from a bound that was always this.
const MAX_MESSAGE_CHARS: usize = 1_048_576;

/// The longest operation id a steer may carry.
///
/// Mirrored for the reason `MAX_MESSAGE_CHARS` above is: importing the wire
/// type's constant would make a bound that MOVED read the same as a bound that
/// was always this, and the sentence below is a public one.
const MAX_OPERATION_ID_BYTES: usize = 2647;

/// The sentence an operation id outside that bound earns.
const OPERATION_ID_DETAIL: &str = "operation_id, when sent, must be 1 to 2647 bytes with no NUL character; omit it to send without retry protection";

/// The sentence a message holding NUL earns.
const MESSAGE_NUL_DETAIL: &str = "message must not contain a NUL character";

/// The sentence a message past the text ceiling earns, naming it.
const MESSAGE_CEILING_DETAIL: &str = "Input exceeds the maximum length of 1,048,576 characters.";

/// One fully authorised steer at a fresh router holding one scoped person.
async fn steering(body: &str) -> axum::response::Response {
    let router = Fleet::new()
        .with_person(TENANT_KEY, SUBJECT, FLEET_WRITE)
        .router();
    let path = format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/messages");
    harness::send(&router, Method::POST, &path, Some(TENANT_KEY), body).await
}

/// A steer body carrying `message`, already escaped by `serde`.
fn steer_of(message: &str) -> String {
    serde_json::json!({ "message": message }).to_string()
}

/// A steer body carrying an operation id alongside its message.
fn steer_with(operation_id: &str, message: &str) -> String {
    serde_json::json!({ "message": message, "operation_id": operation_id }).to_string()
}

/// One red PNG pixel. The text endpoint accepts the original bytes as an attachment.
const RED_PIXEL: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";

/// A steer with nothing in it is refused before the parser runs.
#[tokio::test]
async fn a_steer_that_carries_no_body_is_refused() {
    let response = steering("").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        field_of(response, "detail").await,
        "request body required",
        "an empty body is named as one, not as unreadable JSON"
    );
}

/// A body this daemon cannot read as a message is refused.
#[tokio::test]
async fn a_body_that_is_not_a_message_is_refused() {
    for body in ["{", "null", "[]", r#""ship it""#, "{}", r#"{"message":7}"#] {
        let response = steering(body).await;
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "{body} is not a steer this surface accepts"
        );
        assert_eq!(
            code_of(response).await,
            error_code::INVALID_REQUEST.as_str(),
            "{body}: an unreadable body is a bad request"
        );
    }
}

#[tokio::test]
async fn a_message_image_past_the_wire_bounds_is_refused() -> Result<(), Box<dyn std::error::Error>>
{
    let mut png = STANDARD.decode(RED_PIXEL)?;
    png.resize(6 * 1024 * 1024, 0);
    let oversized_base64 = STANDARD.encode(png);
    for (media_type, data) in [
        ("image/png", oversized_base64.as_str()),
        ("image/tiff", "SUkqAA=="),
        ("image/png", "iVBORw0KGgo="),
    ] {
        let body = serde_json::json!({
            "message": "What colour is this?",
            "images": [{"media_type": media_type, "data": data}],
        })
        .to_string();
        let response = steering(&body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            code_of(response).await,
            error_code::MESSAGE_IMAGE_INVALID.as_str()
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_message_image_requires_standard_base64() {
    let body = serde_json::json!({
        "message": "Describe the attachment",
        "images": [{"media_type": "image/png", "data": "___="}],
    });
    let response = steering(&body.to_string()).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        field_of(response, "detail").await,
        "Image data must be standard base64"
    );
}

#[tokio::test]
async fn a_message_with_images_must_fit_the_assignment_frame()
-> Result<(), Box<dyn std::error::Error>> {
    // Five images, each below 5 MiB, yield 30 MiB of base64 before the JSON
    // envelope. The HTTP request fits but the runner frame needs its control data.
    let mut png = STANDARD.decode(RED_PIXEL)?;
    png.resize(9 * 1024 * 1024 / 2, 0);
    let image = serde_json::json!({"media_type": "image/png", "data": STANDARD.encode(png)});
    let body = serde_json::json!({"message": "Compare the pictures", "images": vec![image; 5]});
    let response = steering(&body.to_string()).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        field_of(response, "detail").await,
        "The message and its images exceed the runner frame allowance"
    );
    Ok(())
}

/// An empty message is refused, and is told apart from an empty body.
#[tokio::test]
async fn an_empty_message_is_refused_and_named_as_one() {
    let response = steering(&steer_of("")).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        field_of(response, "detail").await,
        "message must not be empty"
    );
}

/// An unusable operation id is refused, and is reported BEFORE the message.
///
/// The ordering is the claim, not a detail of it. One report carries all three
/// mistakes and the handler reads the operation id off it first, so a body that
/// is wrong in two ways at once is the only case that tells a correct ordering
/// from a reversed one: a caller told their message was empty would go fixing
/// the wrong field.
#[tokio::test]
async fn an_unusable_operation_id_is_refused_ahead_of_the_message() {
    for id in [String::new(), "o".repeat(MAX_OPERATION_ID_BYTES + 1)] {
        let sound_message = steering(&steer_with(&id, "ship it")).await;
        assert_eq!(sound_message.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            field_of(sound_message, "detail").await,
            OPERATION_ID_DETAIL,
            "the id is judged even where the message is fine"
        );

        let empty_message = steering(&steer_with(&id, "")).await;
        assert_eq!(
            field_of(empty_message, "detail").await,
            OPERATION_ID_DETAIL,
            "two mistakes in one body answer the id, which is read first"
        );
    }
}

/// An operation id holding NUL, which the ledger's `text` column cannot store,
/// is refused with the operation-id sentence. The store behind this router only
/// reports an outage, so a 400 proves the refusal came before anything was
/// admitted.
#[tokio::test]
async fn test_nul_operation_id_is_refused() {
    let refused = steering(&steer_with("op\u{0}1", "ship it")).await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert_eq!(field_of(refused, "detail").await, OPERATION_ID_DETAIL);
}

/// A message holding NUL, which the run's `jsonb` cast cannot store, is
/// refused with the NUL sentence. The store behind this router only reports
/// an outage, so a 400 proves the refusal came before anything was admitted.
#[tokio::test]
async fn test_nul_message_is_refused() {
    let refused = steering(&steer_of("ship\u{0}it")).await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert_eq!(field_of(refused, "detail").await, MESSAGE_NUL_DETAIL);
}

/// A message past the ceiling is refused naming it, and the ceiling is on
/// DECODED characters.
///
/// The pair is the claim: one character past the ceiling is refused, and a
/// message of newlines whose escaped form is past the ceiling is not — it is
/// under it once decoded, and the decoded text is what the runner reads. Both
/// bodies stay under the 2 MiB the daemon reads of any body.
#[tokio::test]
async fn the_message_bound_is_measured_on_the_decoded_characters() {
    let over = steering(&steer_of(&"a".repeat(MAX_MESSAGE_CHARS + 1))).await;
    assert_eq!(over.status(), StatusCode::BAD_REQUEST);
    assert_eq!(field_of(over, "detail").await, MESSAGE_CEILING_DETAIL);

    let escaped = steering(&steer_of(&"\n".repeat(MAX_MESSAGE_CHARS / 2 + 1))).await;
    assert_ne!(
        escaped.status(),
        StatusCode::BAD_REQUEST,
        "a message that doubles when escaped is bounded on what it decodes to"
    );
}

/// A well-formed steer reaches the store, and the outage is a 503.
///
/// No status read runs before the turn is written, so this proves the message got
/// past the body reader and the ledger's one statement is what refused, not
/// that a steer was silently accepted into a queue nobody polls.
#[tokio::test]
async fn a_well_formed_steer_reaches_the_store_and_reports_the_outage() {
    for message in [
        "ship it",
        "line one\nline \"two\"",
        "an emoji lands here \u{2728}",
        &"a".repeat(MAX_MESSAGE_CHARS),
    ] {
        let response = steering(&steer_of(message)).await;
        assert_eq!(
            response.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "a steer must reach the ingress check"
        );
        assert_eq!(
            code_of(response).await,
            error_code::INTERNAL_DB_UNAVAILABLE.as_str(),
            "the refusal is the datastore's"
        );
    }
}
