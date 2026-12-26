//! A fleet's create and change bodies, bounded before they reach the store.

use af_validate::{Sentences, TEXT_TOO_LONG, nul_free};
use afd_api_wire::fleet::{CreateFleetRequest, PatchFleetRequest};
use garde::{Unvalidated, Valid};

use crate::handler::{Refusal, input::body};

/// The refusal an empty first message earns.
const DETAIL_MESSAGE_EMPTY: &str = "Message cannot be empty";

/// The refusal a first message holding NUL earns.
const DETAIL_MESSAGE_NUL: &str = "Message cannot contain a null character";

/// The refusal an unusable retry key earns.
pub(super) const DETAIL_OPERATION_ID: &str = "operation_id must be a UUIDv7";

/// The refusal a model reference outside its bound earns.
const DETAIL_MODEL_REF: &str = "Model must be 1 to 1,048,576 characters, without a null character";

/// The refusal a name outside a fleet name's bound earns.
const DETAIL_NAME: &str = "Fleet name must be 1 to 64 lower-case letters, digits or hyphens";

/// The refusal an invalid initial checkout repository entry earns.
const DETAIL_REPOSITORIES: &str =
    "repositories must contain valid provider, repository, and base_branch values";

/// A refused create's sentence by the field its report names; the message,
/// which every other refusal reports, answers the text ceiling's own.
const CREATE_SENTENCES: Sentences = Sentences::new(
    &[
        ("operation_id", DETAIL_OPERATION_ID),
        ("model_ref", DETAIL_MODEL_REF),
        ("name", DETAIL_NAME),
        ("repositories", DETAIL_REPOSITORIES),
        ("repositories[].provider", DETAIL_REPOSITORIES),
        ("repositories[].repository", DETAIL_REPOSITORIES),
        ("repositories[].base_branch", DETAIL_REPOSITORIES),
    ],
    TEXT_TOO_LONG,
);

/// A refused change's sentence by the field its report names.
const PATCH_SENTENCES: Sentences = Sentences::new(&[("model_ref", DETAIL_MODEL_REF)], DETAIL_NAME);

/// The create body, proved inside its bounds with a non-empty message.
///
/// # Errors
/// A body that is not the create's shape, an empty message, or the sentence of
/// the first field out of its bound; a message past the ceiling answers the
/// ceiling's own.
pub(super) fn create(bytes: &[u8]) -> Result<Valid<CreateFleetRequest>, Refusal> {
    let valid = create_allowing_empty(bytes)?;
    if valid.message.is_empty() {
        return Err(Refusal::malformed(DETAIL_MESSAGE_EMPTY));
    }
    Ok(valid)
}

/// The create body for multipart requests, where `message` may be empty when
/// files are attached.
///
/// # Errors
/// Same as [`create`], except an empty `message` is permitted.
pub(super) fn create_allowing_empty(bytes: &[u8]) -> Result<Valid<CreateFleetRequest>, Refusal> {
    let request = body::<CreateFleetRequest>(bytes)?;
    let message_nul = nul_free(&request.message, &()).is_err();
    Unvalidated::new(request).validate().map_err(|report| {
        let picked = CREATE_SENTENCES.pick(&report);
        if picked != TEXT_TOO_LONG {
            Refusal::malformed(picked)
        } else if message_nul {
            Refusal::malformed(DETAIL_MESSAGE_NUL)
        } else {
            Refusal::input_too_long()
        }
    })
}

/// Empty-message refusal sentence reused after multipart finds zero files.
pub(super) const fn empty_message_detail() -> &'static str {
    DETAIL_MESSAGE_EMPTY
}

/// The change body, proved inside its bounds.
///
/// # Errors
/// A body that is not the change's shape, and the sentence of the first field
/// out of its bound.
pub(super) fn patch(bytes: &[u8]) -> Result<Valid<PatchFleetRequest>, Refusal> {
    Unvalidated::new(body::<PatchFleetRequest>(bytes)?)
        .validate()
        .map_err(|report| Refusal::malformed(PATCH_SENTENCES.pick(&report)))
}

#[cfg(test)]
mod tests {
    use super::create_allowing_empty;

    #[test]
    fn create_allowing_empty_distinguishes_nul_oversize_and_other_validation_errors() {
        let nul = br#"{"operation_id":"op-1","message":"bad\u0000msg"}"#;
        assert!(create_allowing_empty(nul).err().is_some());

        let too_long = format!(
            r#"{{"operation_id":"op-2","message":"{}"}}"#,
            "a".repeat(af_validate::TEXT_MAX_CHARS + 1)
        );
        assert!(create_allowing_empty(too_long.as_bytes()).err().is_some());

        let bad_op = br#"{"operation_id":"","message":"ok"}"#;
        assert!(create_allowing_empty(bad_op).err().is_some());

        let upper_op = br#"{"operation_id":"0199A0B0-0000-7000-8000-0000000000AA","message":""}"#;
        assert!(create_allowing_empty(upper_op).err().is_some());
    }

    #[tokio::test]
    async fn create_allowing_empty_maps_nested_repository_validation_to_invalid_request() {
        use axum::response::IntoResponse as _;

        for payload in [
            br#"{"operation_id":"0199a0b0-0000-7000-8000-0000000000aa","message":"hi","repositories":[{"provider":"github","repository":"not-a-repo"}]}"#
                .as_slice(),
            br#"{"operation_id":"0199a0b0-0000-7000-8000-0000000000aa","message":"hi","repositories":[{"provider":"github","repository":"acme/web","base_branch":"@"}]}"#
                .as_slice(),
        ] {
            let refusal = create_allowing_empty(payload).err();
            assert!(
                refusal.is_some(),
                "expected refusal for invalid nested repository"
            );
            if let Some(refusal) = refusal {
                let response = refusal.into_response();
                assert_eq!(response.status(), http::StatusCode::BAD_REQUEST);
                let bytes = axum::body::to_bytes(response.into_body(), 4096)
                    .await
                    .unwrap_or_default();
                let text = String::from_utf8_lossy(&bytes);
                assert!(
                    text.contains(af_core::error_code::INVALID_REQUEST.as_str()),
                    "{text}"
                );
            }
        }
    }
}
