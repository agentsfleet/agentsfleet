//! Request parsing, field validation, and stored payload encoding for fleet steers.

use af_core::id::Uuid7;
use af_validate::{Sentences, TEXT_TOO_LONG, nul_free};
use af_wire::turn::SteerRequest;
use afd_http::handler::Refusal;
use axum::body::Bytes;
use garde::Validate as _;

const DETAIL_BODY_REQUIRED: &str = "request body required";
const DETAIL_MALFORMED_JSON: &str = "Request body is not valid JSON";
pub(super) const DETAIL_MESSAGE_EMPTY: &str = "Message cannot be empty";
pub(super) const DETAIL_MESSAGE_NUL: &str = "Message cannot contain a null character";
const DETAIL_MULTIPART_OP_ID: &str = "Multipart messages require a UUIDv7 operation_id";
pub(super) const DETAIL_MULTIPART_UPLOAD_IDS: &str =
    "Multipart messages cannot also set upload_ids";
const DETAIL_OPERATION_ID_INVALID: &str = "operation_id, when sent, must be 1 to 2631 bytes with no NUL character; omit it to send without retry protection";
pub(super) const DETAIL_UPLOAD_IDS_INVALID: &str = afd_turns::error::DETAIL_INVALID_UPLOAD;

const SENTENCES: Sentences = Sentences::new(
    &[
        ("operation_id", DETAIL_OPERATION_ID_INVALID),
        ("upload_ids[]", DETAIL_UPLOAD_IDS_INVALID),
    ],
    TEXT_TOO_LONG,
);

pub(super) fn stored_payload(
    message: &str,
    uploads: &[Uuid7],
    reply_to_fleet_id: Option<&Uuid7>,
) -> Result<String, Refusal> {
    #[derive(serde::Serialize)]
    struct Payload<'a> {
        message: &'a str,
        #[serde(skip_serializing_if = "<[Uuid7]>::is_empty")]
        uploads: &'a [Uuid7],
        #[serde(skip_serializing_if = "Option::is_none")]
        reply_to_fleet_id: Option<&'a Uuid7>,
    }
    serde_json::to_string(&Payload {
        message,
        uploads,
        reply_to_fleet_id,
    })
    .map_err(|_unencodable| Refusal::malformed(DETAIL_MALFORMED_JSON))
}

fn validate_steer_fields(request: &SteerRequest<'_>) -> Result<(), Refusal> {
    if let Err(report) = request.validate() {
        let picked = SENTENCES.pick(&report);
        let message = &request.message;
        return Err(if picked != TEXT_TOO_LONG {
            Refusal::malformed(picked)
        } else if nul_free(message, &()).is_err() {
            Refusal::malformed(DETAIL_MESSAGE_NUL)
        } else {
            Refusal::input_too_long()
        });
    }
    Ok(())
}

pub(super) fn read_steer(body: &Bytes) -> Result<(SteerRequest<'_>, Vec<Uuid7>), Refusal> {
    if body.is_empty() {
        return Err(Refusal::malformed(DETAIL_BODY_REQUIRED));
    }
    let request: SteerRequest<'_> = afd_http::handler::read_body(body)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_JSON))?;
    validate_steer_fields(&request)?;
    let upload_ids = request
        .upload_ids
        .iter()
        .map(|raw| {
            Uuid7::parse(raw).map_err(|_unparseable| Refusal::malformed(DETAIL_UPLOAD_IDS_INVALID))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if request.message.is_empty() && upload_ids.is_empty() {
        return Err(Refusal::malformed(DETAIL_MESSAGE_EMPTY));
    }
    Ok((request, upload_ids))
}

pub(super) fn read_multipart_request(
    body: &[u8],
) -> Result<(String, Uuid7, Option<String>), Refusal> {
    if body.is_empty() {
        return Err(Refusal::malformed(DETAIL_BODY_REQUIRED));
    }
    let request: SteerRequest<'_> = afd_http::handler::read_body(body)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_JSON))?;
    validate_steer_fields(&request)?;
    if !request.upload_ids.is_empty() {
        return Err(Refusal::malformed(DETAIL_MULTIPART_UPLOAD_IDS));
    }
    let operation = request
        .operation_id
        .as_deref()
        .and_then(|raw| Uuid7::parse(raw).ok())
        .ok_or_else(|| Refusal::malformed(DETAIL_MULTIPART_OP_ID))?;
    Ok((
        request.message.into_owned(),
        operation,
        request.reply_to_fleet_id,
    ))
}
