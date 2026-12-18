//! The sentence each refusal tells a caller, named so a suite can assert one
//! without respelling it.

/// The sentence for a datastore that cannot be reached, shared by every plane.
pub(crate) use af_core::error::DETAIL_DATABASE_UNAVAILABLE as DATABASE_UNAVAILABLE;

/// The sentence for a statement that reached the datastore and would not run.
pub(crate) use af_core::error::DETAIL_DATABASE_ERROR as DATABASE_ERROR;

/// The sentence for an internal failure on a sealed row.
pub const OPERATION_FAILED: &str = "Failed to complete the secret operation";

/// `MSG_SECRET_NAME_REQUIRED`.
pub const NAME_REQUIRED: &str = "a secret name is 1 to 64 lowercase letters, digits or `-`";

/// `MSG_SECRET_DATA_REQUIRED`.
pub const DATA_REQUIRED: &str = "secret data must be a non-empty JSON object";

/// `MSG_SECRET_DATA_TOO_LARGE`.
pub const DATA_TOO_LARGE: &str = "secret data exceeds 4KB when stringified";

/// `MSG_SECRET_NOT_FOUND`.
pub const NOT_FOUND: &str = "secret not found in this workspace";

/// `MSG_SECRET_NAME_TAKEN`.
pub const NAME_TAKEN: &str = "a secret with this name already exists in this workspace; replace its value with `agentsfleet secrets update` instead of creating it again";

/// Default refusal sentence when `uq_secrets_workspace_id_meta_host` stops a write.
pub const HOST_TAKEN: &str = "another secret in this workspace already signs in to that host";

/// The refusal sentence when `fk_tenant_models_secret` stops a secret delete.
pub const STILL_REFERENCED: &str = "Secret is referenced by model registry entries";

/// A `provider_key` missing its `provider` string.
pub const PROVIDER_REQUIRED: &str = "provider_key requires a non-empty string provider field";

/// A `provider_key` carrying `openai-compatible`.
pub const PROVIDER_MUST_BE_CUSTOM_ENDPOINT: &str =
    "provider openai-compatible must be saved with kind custom_endpoint";

/// A `custom_endpoint` missing `provider: "openai-compatible"`.
pub const CUSTOM_ENDPOINT_PROVIDER_REQUIRED: &str =
    "custom_endpoint requires provider to be openai-compatible";

/// A `custom_secret` or `platform_key` carrying a `provider` field.
pub const PROVIDER_NOT_ALLOWED: &str = "this secret kind must not carry a provider field; save a provider_key or custom_endpoint instead";

/// A `webhook_secret` whose body is not `{ "webhook_secret": "<non-empty>" }`.
pub const WEBHOOK_SECRET_INVALID: &str =
    "webhook_secret data must be an object with only a non-empty webhook_secret string";

/// A `platform_key` saved under a name outside the closed platform list.
pub const PLATFORM_NAME_INVALID: &str = "platform_key name must be one of mail-smtp, memory-openai, analytics-posthog, approval-signing, or a known app-, decision-, search- or storage- name";

/// A write whose kind does not match the stored row's kind.
pub const KIND_MISMATCH: &str = "secret kind does not match the stored row";

/// A row whose stored kind this daemon does not recognize.
pub const UNPLACEABLE: &str =
    "this secret has an unrecognized kind; delete it by name and save it again";
