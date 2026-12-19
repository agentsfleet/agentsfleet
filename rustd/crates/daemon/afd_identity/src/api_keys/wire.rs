//! Clerk Backend API (`v1/api_keys`) wire shapes and response classifiers.

use afd_auth::api_key::{ApiKeyVerifyError, VerifiedApiKey};
use afd_auth::principal::Subject;
use jiff::Timestamp;
use serde::Deserialize;

use crate::error::{ApiKeyStoreError, Result};

use super::{CreatedProviderApiKey, ProviderApiKey};
use af_crypto::secret::SecretString;

/// Serializes `POST {api_base}/api_keys` JSON body infallibly.
pub(super) fn create_api_key_body(kind: &str, subject: &str, name: &str) -> String {
    serde_json::json!({
        "type": kind,
        "subject": subject,
        "name": name,
    })
    .to_string()
}

/// Serializes `POST {api_base}/api_keys/verify` JSON body infallibly.
pub(super) fn verify_api_key_body(secret: &str) -> String {
    serde_json::json!({ "secret": secret }).to_string()
}

/// Serializes `POST {api_base}/api_keys/{id}/revoke` JSON body infallibly.
pub(super) fn revoke_api_key_body(revocation_reason: &str) -> String {
    serde_json::json!({ "revocation_reason": revocation_reason }).to_string()
}

/// A Clerk Backend API key resource.
#[derive(Deserialize)]
pub(super) struct ClerkApiKeyDto {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) subject: String,
    #[serde(default)]
    pub(super) secret: Option<String>,
    #[serde(default)]
    pub(super) revoked: bool,
    #[serde(default)]
    pub(super) expired: bool,
    pub(super) created_at: i64,
    #[serde(default)]
    pub(super) updated_at: Option<i64>,
}

/// Response envelope for `GET {api_base}/api_keys`.
#[derive(Deserialize)]
pub(super) struct ClerkApiKeyListDto {
    pub(super) data: Vec<ClerkApiKeyDto>,
    #[serde(default)]
    pub(super) total_count: Option<usize>,
}

/// Clerk Backend API error envelope.
#[derive(Debug, Deserialize)]
struct ClerkErrorEnvelope {
    #[serde(default)]
    errors: Vec<ClerkErrorEntry>,
}

#[derive(Debug, Deserialize)]
struct ClerkErrorEntry {
    #[serde(default)]
    code: String,
}

/// Converts Clerk's millisecond Unix epoch timestamp into a `jiff::Timestamp`.
pub(super) fn ms_to_timestamp(ms: i64) -> Option<Timestamp> {
    Timestamp::from_millisecond(ms).ok()
}

fn decode_unavailable(op: &'static str) -> ApiKeyStoreError {
    let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
    tracing::warn!(op, error_code, event = "clerk_api_keys_decode_unavailable");
    ApiKeyStoreError::Unavailable
}

/// Converts a Clerk `POST /api_keys/verify` 200 payload into [`VerifiedApiKey`].
pub(super) fn decode_verified(body: &[u8]) -> Result<VerifiedApiKey, ApiKeyVerifyError> {
    let dto: ClerkApiKeyDto = af_core::json::object_from_slice(body).map_err(|_parse_err| {
        let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
        tracing::warn!(error_code, event = "clerk_api_keys_verify_decode_failed");
        ApiKeyVerifyError::Unavailable
    })?;
    if dto.revoked {
        return Err(ApiKeyVerifyError::Revoked);
    }
    if dto.expired {
        return Err(ApiKeyVerifyError::Expired);
    }
    let subject = Subject::new(&dto.subject).map_err(|_invalid_subject| {
        let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
        tracing::warn!(error_code, event = "clerk_api_keys_verify_invalid_subject");
        ApiKeyVerifyError::Unavailable
    })?;
    Ok(VerifiedApiKey {
        id: dto.id.into_boxed_str(),
        subject,
        name: dto.name.into_boxed_str(),
    })
}

/// Classifies a non-2xx Clerk `POST /api_keys/verify` response.
///
/// HTTP `401` from Clerk Backend API signals that this daemon's `CLERK_SECRET_KEY`
/// was rejected (an operator outage, not a bad caller API key) and therefore maps
/// to [`ApiKeyVerifyError::Unavailable`], matching `ProviderClaims::classify`.
pub(super) fn classify_verify_failure(status: u16, body: &[u8]) -> ApiKeyVerifyError {
    if !matches!(status, 400 | 404) {
        return ApiKeyVerifyError::Unavailable;
    }
    if let Ok(envelope) = af_core::json::object_from_slice::<ClerkErrorEnvelope>(body) {
        for entry in &envelope.errors {
            match entry.code.as_str() {
                "authentication_invalid" | "authorization_invalid" => {
                    return ApiKeyVerifyError::Unavailable;
                }
                "api_key_revoked" | "revoked" => return ApiKeyVerifyError::Revoked,
                "api_key_expired" | "expired" => return ApiKeyVerifyError::Expired,
                _ => {}
            }
        }
    }
    ApiKeyVerifyError::Invalid
}

/// Converts a Clerk `POST /api_keys` 200/201 payload into [`CreatedProviderApiKey`].
pub(super) fn decode_created(body: &[u8]) -> Result<CreatedProviderApiKey, ApiKeyStoreError> {
    let dto: ClerkApiKeyDto = af_core::json::object_from_slice(body)
        .map_err(|_parse_err| decode_unavailable("create"))?;
    let secret = dto.secret.ok_or_else(|| decode_unavailable("create"))?;
    let created_at = ms_to_timestamp(dto.created_at).ok_or_else(|| decode_unavailable("create"))?;
    Ok(CreatedProviderApiKey {
        id: dto.id.into_boxed_str(),
        name: dto.name.into_boxed_str(),
        secret: SecretString::new(secret),
        created_at,
    })
}

/// Converts a Clerk `ClerkApiKeyDto` into a metadata-only [`ProviderApiKey`].
pub(super) fn to_summary(dto: ClerkApiKeyDto) -> Result<ProviderApiKey, ApiKeyStoreError> {
    let created_at = ms_to_timestamp(dto.created_at).ok_or_else(|| decode_unavailable("list"))?;
    let revoked_at = if dto.revoked {
        let ms = dto.updated_at.unwrap_or(dto.created_at);
        Some(ms_to_timestamp(ms).ok_or_else(|| decode_unavailable("list"))?)
    } else {
        None
    };
    Ok(ProviderApiKey {
        id: dto.id.into_boxed_str(),
        name: dto.name.into_boxed_str(),
        revoked: dto.revoked,
        created_at,
        revoked_at,
    })
}

/// Whether a Clerk 400/409 error indicates a duplicate API key name.
pub(super) fn is_duplicate_error(status: u16, body: &[u8]) -> bool {
    if status == 409 {
        return true;
    }
    if status != 400 && status != 422 {
        return false;
    }
    af_core::json::object_from_slice::<ClerkErrorEnvelope>(body).is_ok_and(|env| {
        env.errors.iter().any(|e| {
            matches!(
                e.code.as_str(),
                "already_exists"
                    | "duplicate_name"
                    | "duplicate_record"
                    | "form_identifier_exists"
                    | "api_key_already_exists"
                    | "api_key_duplicate_name"
            )
        })
    })
}
