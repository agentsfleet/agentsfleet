//! The sentences this plane's refusals carry.
//!
//! Every one is pinned byte for byte, because a dashboard branches on some of
//! them and a client prints the rest.

/// The detail a caller is told when the database cannot be reached.
pub(crate) use af_core::error::DETAIL_DATABASE_UNAVAILABLE;

/// The detail a caller is told when a statement would not run.
pub(crate) use af_core::error::DETAIL_DATABASE_ERROR;

/// Its refusal for a name outside the character set or the bound.
pub const DETAIL_APIKEY_NAME: &str =
    "The key's name must be 1 to 2,668 characters: letters, digits, hyphens and underscores";

/// Its refusal for an id naming no key this tenant holds.
pub const DETAIL_APIKEY_NOT_FOUND: &str = "API key not found";

/// Its refusal for a name this tenant already uses.
pub const DETAIL_APIKEY_NAME_TAKEN: &str = "Key name already exists in this tenant";

/// Its refusal for a revoke of an already-revoked key.
pub const DETAIL_APIKEY_ALREADY_REVOKED: &str = "API key is already revoked";

/// Its refusal for an attempt to bring a revoked key back.
pub const DETAIL_APIKEY_READONLY_FIELD: &str =
    "active cannot be set to true; mint a new key instead";

/// Its refusal for a delete of a key that is still live.
pub const DETAIL_APIKEY_MUST_REVOKE_FIRST: &str = "Active key must be revoked before deletion";

/// Its refusal for a malformed provider API-key identifier.
pub const DETAIL_APIKEY_ID: &str =
    "That is not an API key's identifier. Copy it from the list of API keys";

/// The detail when the identity provider cannot serve an API-key operation.
pub const DETAIL_PROVIDER_UNAVAILABLE: &str = "Identity provider unavailable";

/// The refusal any verb answers a proven subject with no `identity.users` row with.
///
/// Family-neutral on purpose: the credential mint, the credential revoke and the
/// caller-identity read all reach it, because "this credential is good and names
/// nobody here" is one fact whoever asked.
pub const DETAIL_UNKNOWN_SUBJECT: &str = "Authenticated subject has no user record";

/// The create verb's refusal for a name carrying a character it will not store.
///
/// Control characters, bidirectional overrides and the line separators — the
/// set the workspace-name parser refuses, because each of them lets a name lie
/// about itself in a list or a log line.
pub const DETAIL_WORKSPACE_NAME_INVALID: &str = "Workspace name contains unsupported characters";

/// Its refusal for a name past the cap.
///
/// The bound is in bytes, which is one for a Latin letter and up to four for
/// another script's.
pub const DETAIL_WORKSPACE_NAME_TOO_LONG: &str = "Workspace name must be 2,668 bytes or fewer";

/// Its refusal for a name this tenant already uses.
pub const DETAIL_WORKSPACE_NAME_EXISTS: &str = "A workspace with this name already exists";

/// Its refusal for a tenant claim naming no tenant row.
///
/// A 401 rather than a 403: the session itself is stale — its tenant is gone —
/// so re-authenticating is exactly the remedy.
pub const DETAIL_WORKSPACE_TENANT_VANISHED: &str = "Tenant on session does not exist";

/// The catalogue read's report of a page statement that would not answer.
///
/// Answered under the library family's own transient code rather than the
/// generic internal one.
pub const DETAIL_LIBRARY_PAGE_UNAVAILABLE: &str = "Failed to build the catalogue page";

/// Its refusal for a charges cursor it never issued.
///
/// Lower-case and terse where the keyset cursor's refusals are sentences,
/// because this exact spelling is on the wire and a client may match on it.
pub const DETAIL_CHARGES_CURSOR_INVALID: &str = "invalid cursor";

/// The refusal an invite that can no longer be accepted earns: never issued,
/// expired, revoked, or already somebody else's.
pub const DETAIL_INVITE_NOT_FOUND: &str = "Invite not found";

/// The refusal an accept from the wrong account earns. Names no address.
pub const DETAIL_INVITE_EMAIL_MISMATCH: &str = "Invite is for another email address";

/// The refusal inviting an address that belongs to the account earns.
pub const DETAIL_INVITE_MEMBER: &str = "Address already a member";

/// The refusal inviting an address with a pending invite earns.
pub const DETAIL_INVITE_PENDING: &str = "Address already invited";

/// The refusal removing an account's last owner earns.
pub const DETAIL_MEMBER_LAST_OWNER: &str = "Account must keep an owner";

/// The refusal an address that is not one earns.
pub const DETAIL_INVITE_EMAIL_INVALID: &str = "email must be a valid address";
