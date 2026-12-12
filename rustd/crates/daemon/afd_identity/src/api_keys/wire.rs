//! Clerk Backend API (`v1/api_keys`) wire shapes and response classifiers.

use afd_auth::api_key::{ApiKeyVerifyError, VerifiedApiKey};
use afd_auth::principal::Subject;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::error::{ApiKeyStoreError, Result};

use super::{CreatedProviderApiKey, ProviderApiKey};
use af_crypto::secret::SecretString;

/// Request body for `POST {api_base}/api_keys`.
#[derive(Debug, Serialize)]
pub(super) struct CreateApiKeyBody<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) subject: &'a str,
    pub(super) name: &'a str,
}

/// Request body for `POST {api_base}/api_keys/verify`.
pub(super) struct VerifyApiKeyBody<'a> {
    pub(super) secret: &'a str,
}

impl Serialize for VerifyApiKeyBody<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let mut state = serializer.serialize_struct("VerifyApiKeyBody", 1)?;
        state.serialize_field("secret", self.secret)?;
        state.end()
    }
}

/// Request body for `POST {api_base}/api_keys/{id}/revoke`.
#[derive(Debug, Serialize)]
pub(super) struct RevokeApiKeyBody<'a> {
    pub(super) revocation_reason: &'a str,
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
    pub(super) total_count: usize,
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

/// Converts a Clerk `POST /api_keys/verify` 200 payload into [`VerifiedApiKey`].
pub(super) fn decode_verified(body: &[u8]) -> Result<VerifiedApiKey, ApiKeyVerifyError> {
    let dto: ClerkApiKeyDto = af_core::json::object_from_slice(body).map_err(|_parse_err| {
        tracing::warn!(event = "clerk_api_keys_verify_decode_failed");
        ApiKeyVerifyError::Unavailable
    })?;
    if dto.revoked {
        return Err(ApiKeyVerifyError::Revoked);
    }
    if dto.expired {
        return Err(ApiKeyVerifyError::Expired);
    }
    let subject = Subject::new(&dto.subject).map_err(|_invalid_subject| {
        tracing::warn!(event = "clerk_api_keys_verify_invalid_subject");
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
            let code = entry.code.as_str();
            if code == "authentication_invalid" || code == "authorization_invalid" {
                return ApiKeyVerifyError::Unavailable;
            }
            if code.contains("revoked") {
                return ApiKeyVerifyError::Revoked;
            }
            if code.contains("expired") {
                return ApiKeyVerifyError::Expired;
            }
        }
    }
    ApiKeyVerifyError::Invalid
}

/// Converts a Clerk `POST /api_keys` 200/201 payload into [`CreatedProviderApiKey`].
pub(super) fn decode_created(body: &[u8]) -> Result<CreatedProviderApiKey, ApiKeyStoreError> {
    let dto: ClerkApiKeyDto = af_core::json::object_from_slice(body).map_err(|_parse_err| {
        tracing::warn!(op = "create", event = "clerk_api_keys_decode_unavailable");
        ApiKeyStoreError::Unavailable
    })?;
    let secret = dto.secret.ok_or_else(|| {
        tracing::warn!(op = "create", event = "clerk_api_keys_decode_unavailable");
        ApiKeyStoreError::Unavailable
    })?;
    let created_at = ms_to_timestamp(dto.created_at).ok_or_else(|| {
        tracing::warn!(op = "create", event = "clerk_api_keys_decode_unavailable");
        ApiKeyStoreError::Unavailable
    })?;
    Ok(CreatedProviderApiKey {
        id: dto.id.into_boxed_str(),
        name: dto.name.into_boxed_str(),
        secret: SecretString::new(secret),
        created_at,
    })
}

/// Converts a Clerk `ClerkApiKeyDto` into a metadata-only [`ProviderApiKey`].
pub(super) fn to_summary(dto: ClerkApiKeyDto) -> Result<ProviderApiKey, ApiKeyStoreError> {
    let created_at = ms_to_timestamp(dto.created_at).ok_or_else(|| {
        tracing::warn!(op = "list", event = "clerk_api_keys_decode_unavailable");
        ApiKeyStoreError::Unavailable
    })?;
    let revoked_at = if dto.revoked {
        let ms = dto.updated_at.unwrap_or(dto.created_at);
        Some(ms_to_timestamp(ms).ok_or_else(|| {
            tracing::warn!(op = "list", event = "clerk_api_keys_decode_unavailable");
            ApiKeyStoreError::Unavailable
        })?)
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
        env.errors
            .iter()
            .any(|e| e.code.contains("exists") || e.code.contains("duplicate"))
    })
}
