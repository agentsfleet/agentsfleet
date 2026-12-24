//! SQL statements for Postgres-backed self-hosted user API keys (`identity.api_keys`).

/// Inserts a newly minted API key for an existing `identity.users` subject.
pub const INSERT: &str = include_str!("apikey/insert.sql");

/// Resolves an active or revoked API key by its SHA-256 `token_hash`.
pub const SELECT_BY_HASH: &str = include_str!("apikey/select_by_hash.sql");

/// Lists all API keys owned by an `oidc_subject`, newest first.
pub const LIST_BY_SUBJECT: &str = include_str!("apikey/list_by_subject.sql");

/// Looks up one API key owned by an `oidc_subject` to distinguish missing vs revoked.
pub const SELECT_FOR_SUBJECT: &str = include_str!("apikey/select_for_subject.sql");

/// Marks an active API key revoked, returning its `revoked_at` instant.
pub const REVOKE: &str = include_str!("apikey/revoke.sql");

/// Permanently deletes an already-revoked API key owned by an `oidc_subject`.
pub const DELETE: &str = include_str!("apikey/delete.sql");
