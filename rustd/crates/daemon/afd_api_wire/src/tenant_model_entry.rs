//! `/v1/tenants/me/models` — the registry a tenant chooses its provider from.
//!
//! [`crate::tenant_provider`] carries the ONE selection a tenant's runs resolve
//! through. This is the list it is chosen from, and the two are read together:
//! a row's `active` says whether it IS the current selection, and the page's
//! `platform_default` says what the alternative looks like.
//!
//! # Nothing here carries key material, in either direction
//!
//! A row names its credential (`secret_ref`) and reports whether one is stored
//! (`has_key`). It never carries the key, and there is no field it would fit
//! in — the same guarantee `vault.secrets`' projection columns have, since
//! every field below is read out of those columns rather than out of the
//! ciphertext beside them.
//!
//! # Two nulls stay on the wire, and the rest are omitted
//!
//! An absent `provider` or `base_url` is omitted rather than sent as null —
//! that is the shape the dashboard's union narrows on. `total` and
//! `next_cursor` are the exception: HTTP-LIST (`.orly/standards/domains/http-responses.md`)
//! requires both to be PRESENT on every page including the last, so they are
//! always emitted.
//!
//! `total` is always null, and that is not a gap. Counting a keyset page costs
//! the scan the pagination exists to avoid, and the paging rule declares null to mean "not
//! computed" rather than letting the key vanish.

// The longest model identifier is the wire's, one rule on both request types,
// so the bound cannot hold on the create and not on the change. The refusal
// sentence spells the same number; both move together.
use af_wire::inference::MODEL_ID_MAX_BYTES;
use garde::Validate;
use serde::{Deserialize, Serialize};

/// One configured model, as the registry page shows it.
///
/// `id` is the entry's own identity — the `{id}` the item route takes — and not
/// the model's. The model is `model_id`, which is what a provider spells.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelEntryRow<'a> {
    /// The entry's identity.
    pub id: &'a str,
    /// The model this entry configures.
    pub model_id: &'a str,
    /// The vault key name backing it.
    pub secret_ref: &'a str,
    /// The workspace holding the credential. Absent if that workspace is unavailable.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub workspace_id: Option<&'a str>,
    /// The provider label, for the credential kinds that carry one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<&'a str>,
    /// What the credential is, as the server classified it at write time.
    pub kind: &'a str,
    /// The custom endpoint, where one may be displayed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<&'a str>,
    /// Whether a key is stored under that name. Never the key.
    pub has_key: bool,
    // A blank cell, which is different from a zero window and must not render
    // as one.
    /// The catalogue's label for the model. Absent for a model the catalogue
    /// does not carry, which a picker shows by its `model_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<&'a str>,
    /// The context window this model is priced at, in tokens.
    ///
    /// Absent when the catalogue carries no rate for this model. An absent
    /// value does not mean zero.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_cap_tokens: Option<u32>,
    /// The input rate, in nanos per million tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(with = "af_wire::nanos::option")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<af_wire::nanos::Decimal>))]
    pub input_nanos_per_mtok: Option<i64>,
    /// The cached-input rate, likewise.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(with = "af_wire::nanos::option")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<af_wire::nanos::Decimal>))]
    pub cached_input_nanos_per_mtok: Option<i64>,
    /// The output rate, likewise.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(with = "af_wire::nanos::option")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<af_wire::nanos::Decimal>))]
    pub output_nanos_per_mtok: Option<i64>,
    /// Whether this entry is the tenant's current selection.
    pub active: bool,
    /// When it was first stored.
    #[serde(with = "af_wire::instant")]
    pub created_at: jiff::Timestamp,
}

/// The deployment's platform default, as the page's Default row shows it.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlatformDefaultRow<'a> {
    /// The provider the default belongs to.
    pub provider: &'a str,
    /// The model it selects.
    pub model: &'a str,
    /// The catalogue's label for the model. Absent when the catalogue
    /// carries no price for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<&'a str>,
    /// The context window the catalogue prices it at.
    pub context_cap_tokens: u32,
    /// The input rate, in nanos per million tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(with = "af_wire::nanos::option")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<af_wire::nanos::Decimal>))]
    pub input_nanos_per_mtok: Option<i64>,
    /// The cached-input rate, likewise.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(with = "af_wire::nanos::option")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<af_wire::nanos::Decimal>))]
    pub cached_input_nanos_per_mtok: Option<i64>,
    /// The output rate, likewise.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(with = "af_wire::nanos::option")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<af_wire::nanos::Decimal>))]
    pub output_nanos_per_mtok: Option<i64>,
}

/// `GET /v1/tenants/me/models` — one page of the registry.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelEntriesResponse<'a> {
    // `models`, not `items`: renaming a shipped v1 field is what
    // HTTP-BREAK (`.orly/standards/domains/http-surface.md`) forbids. `total` and
    // `next_cursor` were ADDED beside it, so the page became navigable without
    // breaking a client.
    /// The registered models, newest first.
    pub models: Vec<ModelEntryRow<'a>>,
    /// Always null — see the module note.
    pub total: Option<u64>,
    /// Where the next page resumes, or null on the last one.
    pub next_cursor: Option<String>,
    /// Whether an active platform-default row exists at all.
    //
    // Derived from the same read as `platform_default`, so the two cannot
    // disagree about whether there is one.
    pub platform_default_available: bool,
    /// The default's identity, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform_default: Option<PlatformDefaultRow<'a>>,
}

/// What a create and a model change both answer with.
///
/// One shape for both verbs because both say the same thing — which entry now
/// stands — and the status code is what distinguishes them.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoredModelEntry<'a> {
    /// The entry's identity.
    pub id: &'a str,
    /// The model it configures.
    pub model_id: &'a str,
    /// The vault key name backing it.
    pub secret_ref: &'a str,
    /// The workspace holding the credential. Absent if that workspace is unavailable.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub workspace_id: Option<&'a str>,
    /// When it was first stored.
    #[serde(with = "af_wire::instant")]
    pub created_at: jiff::Timestamp,
}

/// Registers a model against a stored credential.
///
/// Unknown request fields are refused.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateModelEntryRequest {
    /// The workspace holding the credential. Must belong to your account.
    #[garde(skip)]
    pub workspace_id: String,
    /// The model to register.
    #[garde(
        length(bytes, min = 1, max = MODEL_ID_MAX_BYTES),
        custom(af_validate::rules::nul_free)
    )]
    pub model_id: String,
    /// The credential to back it with. Immutable once the entry exists.
    // Bounded below only: the ceiling belongs to the vault's key name, which
    // refuses a reference no secret could carry — a length here would be a
    // second opinion about someone else's column.
    #[garde(
        length(bytes, min = 1, max = 128),
        custom(af_validate::rules::nul_free)
    )]
    pub secret_ref: String,
}

/// `PATCH /v1/tenants/me/models/{id}` — point an entry at another model.
//
// There is no `secret_ref` field and adding one would be a different verb: the
// same model on a different credential is a DIFFERENT entry, which is what the
// table's domain key says.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct UpdateModelEntryRequest {
    /// The model to point at.
    #[garde(
        length(bytes, min = 1, max = MODEL_ID_MAX_BYTES),
        custom(af_validate::rules::nul_free)
    )]
    pub model_id: String,
}

#[cfg(test)]
#[path = "tenant_model_entry_tests.rs"]
mod tests;
