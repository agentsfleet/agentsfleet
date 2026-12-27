//! The workspace secret surface's payloads: create, list, replace.
//!
//! There is no response shape carrying a stored value, and no request shape
//! asking for one. A secret is write-only by design — `SecretSummary` in
//! `public/openapi/` documents the descriptors and nothing else.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

/// Stores one secret under a name you choose.
///
/// Unknown fields are refused (`deny_unknown_fields`). Every write states its
/// `kind` explicitly (`custom_secret`, `provider_key`, `custom_endpoint`,
/// `platform_key`, or `webhook_secret`).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreSecretRequest<'a> {
    /// Secret name: 1 to 64 lowercase letters, digits, or `-`.
    #[serde(borrow)]
    pub name: Cow<'a, str>,
    /// Secret kind (`custom_secret`, `provider_key`, `custom_endpoint`,
    /// `platform_key`, or `webhook_secret`).
    #[serde(borrow)]
    pub kind: Cow<'a, str>,
    /// The JSON object to seal (at most 1 MiB canonical).
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    #[serde(borrow)]
    pub data: &'a RawValue,
}

/// `PUT /v1/workspaces/{workspace_id}/secrets/{name}` — replace the body.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplaceSecretRequest<'a> {
    /// Complete replacement JSON object. Fields omitted from this object are removed from the
    /// secret. The secret keeps its stored `kind`.
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    #[serde(borrow)]
    pub data: &'a RawValue,
}

/// What a create and a replace both answer with.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoredSecretResponse<'a> {
    /// The name the secret is stored under.
    pub name: Cow<'a, str>,
}

/// One credential as the list shows it.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretSummary<'a> {
    /// The name the secret is stored under.
    pub name: Cow<'a, str>,
    /// When it was first stored.
    #[serde(with = "af_wire::instant")]
    pub created_at: jiff::Timestamp,
    /// The server's stored kind (`custom_secret`, `provider_key`,
    /// `custom_endpoint`, `platform_key`, `webhook_secret`, `connection`,
    /// `encryption_key`, or `unplaceable`).
    pub kind: &'static str,
    /// The provider label, for `provider_key` and `custom_endpoint`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<Cow<'a, str>>,
    /// The custom endpoint URL, where one may be displayed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<Cow<'a, str>>,
    /// The canonical host this `custom_secret` signs in to, when host-bound.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub host: Option<Cow<'a, str>>,
    /// The sign-in shape (`token`, `basic`, `headers`), present only on `custom_secret` rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub shape: Option<&'static str>,
    /// Active fleets in this workspace that explicitly restricted this secret.
    /// Present only when the caller may read fleets and the secret is inherited
    /// by default (host-bound `custom_secret` or `connection`); an empty list
    /// means every active fleet can use it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub restricted_fleets: Option<Vec<SecretFleet<'a>>>,
}

/// One fleet a secret is available to.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretFleet<'a> {
    /// The fleet's identifier.
    pub id: Cow<'a, str>,
    /// Its current name.
    pub name: Cow<'a, str>,
}

/// `GET /v1/workspaces/{workspace_id}/secrets` — every secret the workspace holds.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretsResponse<'a> {
    /// The rows, by name.
    pub secrets: Vec<SecretSummary<'a>>,
}
