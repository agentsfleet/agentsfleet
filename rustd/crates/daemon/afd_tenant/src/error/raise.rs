//! Contextual constructors for tenant failures.

use super::{ApiKeyField, Error, ErrorKind, InviteConflict};

/// Reports a statement that failed, naming what it was doing.
pub(crate) fn query(context: &'static str) -> impl Fn(sqlx::Error) -> Error {
    move |source| Error::new(ErrorKind::Query { context, source })
}

/// Reports a membership row whose role this build does not know.
pub(crate) fn role_unknown(stored: &str) -> Error {
    Error::new(ErrorKind::RoleUnknown {
        stored: stored.into(),
    })
}

/// Refuses an api-key field this daemon will not store.
pub(crate) fn apikey_field(field: ApiKeyField) -> Error {
    Error::new(ErrorKind::ApiKeyFieldInvalid { field })
}

/// Reports an id naming no key this user holds.
#[must_use]
pub fn apikey_not_found() -> Error {
    Error::new(ErrorKind::ApiKeyNotFound)
}

/// Reports a name this user already uses.
#[must_use]
pub fn apikey_name_taken() -> Error {
    Error::new(ErrorKind::ApiKeyNameTaken)
}

/// Reports a revoke of a key that was already revoked.
#[must_use]
pub fn apikey_already_revoked() -> Error {
    Error::new(ErrorKind::ApiKeyAlreadyRevoked)
}

/// Refuses a patch that would bring a revoked key back.
pub(crate) fn apikey_readonly_field() -> Error {
    Error::new(ErrorKind::ApiKeyReadonlyField)
}

/// Refuses a delete of a key that is still live.
#[must_use]
pub fn apikey_must_revoke_first() -> Error {
    Error::new(ErrorKind::ApiKeyMustRevokeFirst)
}

/// Reports that the external identity provider backing API keys is unreachable.
#[must_use]
pub fn provider_unavailable() -> Error {
    Error::new(ErrorKind::ProviderUnavailable)
}

/// Refuses a workspace name carrying a character this daemon will not store.
pub(crate) fn workspace_name_invalid() -> Error {
    Error::new(ErrorKind::WorkspaceNameInvalid)
}

/// Refuses a workspace name past the length cap.
pub(crate) fn workspace_name_too_long() -> Error {
    Error::new(ErrorKind::WorkspaceNameTooLong)
}

/// Refuses a workspace name this tenant already uses.
pub(crate) fn workspace_name_exists() -> Error {
    Error::new(ErrorKind::WorkspaceNameExists)
}

/// Refuses a create whose session names a tenant with no row behind it.
pub(crate) fn workspace_tenant_vanished() -> Error {
    Error::new(ErrorKind::WorkspaceTenantVanished)
}

/// Reports a catalogue page statement that would not answer.
pub(crate) fn library_page_unavailable(source: sqlx::Error) -> Error {
    Error::new(ErrorKind::LibraryPageUnavailable { source })
}

/// Reports a proven subject with no `identity.users` row behind it.
pub(crate) fn unknown_subject() -> Error {
    Error::new(ErrorKind::UnknownSubject)
}

/// Reports an invite that can no longer be accepted.
pub(crate) fn invite_not_found() -> Error {
    Error::new(ErrorKind::InviteNotFound)
}

/// Reports an accept from an account the invite was not sent to.
pub(crate) fn invite_email_mismatch() -> Error {
    Error::new(ErrorKind::InviteEmailMismatch)
}

/// Reports an address that already has a pending invite or belongs to the account.
pub(crate) fn invite_conflict(conflict: InviteConflict) -> Error {
    Error::new(ErrorKind::InviteConflict { conflict })
}

/// Reports a removal that would leave the account with no owner.
pub(crate) fn member_last_owner() -> Error {
    Error::new(ErrorKind::MemberLastOwner)
}

/// Reports an invite address that is not one.
pub(crate) fn email_invalid() -> Error {
    Error::new(ErrorKind::EmailInvalid)
}

/// A paging cursor whose row identifier is malformed.
#[must_use]
pub fn cursor_invalid() -> Error {
    Error::new(ErrorKind::CursorInvalid)
}
