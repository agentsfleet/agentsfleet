//! Registry mappings for every data-only tenant failure.
//!
//! These variants have no lower-level source and many represent losing races
//! that are expensive to force through a datastore. Their public contract is
//! the code, fixed detail and rendered internal diagnosis, so the table drives
//! those three methods for every variant without inventing a cause.

use super::{ApiKeyField, Error, InviteConflict};
use af_core::error_code::{self, ErrorCode};
use std::error::Error as _;

fn data_only_kinds() -> Vec<(&'static str, Error)> {
    let mut kinds = field_kinds();
    kinds.extend([
        ("api-key not found", super::apikey_not_found()),
        ("api-key name taken", super::apikey_name_taken()),
        ("api-key already revoked", super::apikey_already_revoked()),
        ("api-key readonly", super::apikey_readonly_field()),
        ("api-key must revoke", super::apikey_must_revoke_first()),
        ("subject missing", super::unknown_subject()),
        ("workspace name invalid", super::workspace_name_invalid()),
        ("workspace name long", super::workspace_name_too_long()),
        ("workspace name exists", super::workspace_name_exists()),
        (
            "workspace tenant vanished",
            super::workspace_tenant_vanished(),
        ),
    ]);
    kinds.extend(
        team_kinds()
            .into_iter()
            .map(|(label, failure, _code)| (label, failure)),
    );
    kinds
}

/// The refusals that name the field they refused.
fn field_kinds() -> Vec<(&'static str, Error)> {
    vec![
        ("api-key name", super::apikey_field(ApiKeyField::Name)),
        ("api-key id", super::apikey_field(ApiKeyField::Id)),
    ]
}

/// The team failures, each with the wire code the routes and the dashboard
/// branch on: one table, read by both tests below.
fn team_kinds() -> [(&'static str, Error, ErrorCode); 7] {
    [
        (
            "invite not found",
            super::invite_not_found(),
            error_code::INVITE_NOT_FOUND,
        ),
        (
            "invite email mismatch",
            super::invite_email_mismatch(),
            error_code::INVITE_EMAIL_MISMATCH,
        ),
        (
            "invite conflict member",
            super::invite_conflict(InviteConflict::Member),
            error_code::INVITE_CONFLICT,
        ),
        (
            "invite conflict invited",
            super::invite_conflict(InviteConflict::Invited),
            error_code::INVITE_CONFLICT,
        ),
        (
            "member last owner",
            super::member_last_owner(),
            error_code::MEMBER_LAST_OWNER,
        ),
        (
            "email invalid",
            super::email_invalid(),
            error_code::INVALID_REQUEST,
        ),
        (
            "cursor invalid",
            super::cursor_invalid(),
            error_code::INVALID_REQUEST,
        ),
    ]
}

/// A remap would send a refusal down the wrong path.
#[test]
fn team_failures_carry_their_wire_codes() {
    for (label, failure, code) in team_kinds() {
        assert_eq!(failure.code(), code, "{label}: {failure}");
    }
}

/// Both conflicts answer one code; the reason rides along so a refusal can
/// say which remedy applies, and only an invite conflict carries one.
#[test]
fn an_invite_conflict_says_which_one() {
    for conflict in [InviteConflict::Member, InviteConflict::Invited] {
        assert_eq!(
            super::invite_conflict(conflict).invite_conflict(),
            Some(conflict)
        );
    }
    assert_ne!(
        super::invite_conflict(InviteConflict::Member).detail(),
        super::invite_conflict(InviteConflict::Invited).detail()
    );
    assert_eq!(super::invite_not_found().invite_conflict(), None);
}

#[test]
fn every_data_only_failure_has_a_registered_public_contract() {
    let kinds = data_only_kinds();
    assert_eq!(kinds.len(), 19, "the table must grow with the enum");

    for (label, failure) in kinds {
        assert!(!failure.code().as_str().is_empty(), "{label}: code");
        assert!(!failure.detail().is_empty(), "{label}: detail");
        assert!(!failure.to_string().is_empty(), "{label}: display");
        assert!(
            !failure.is_datastore_unavailable(),
            "{label}: data-only failures are not outages"
        );
    }
}

#[test]
fn field_names_render_as_the_wire_spells_them() {
    assert_eq!(ApiKeyField::Name.to_string(), "key_name");
    assert_eq!(ApiKeyField::Id.to_string(), "id");
}

#[test]
fn contextual_database_failures_keep_their_classification_and_cause() {
    let query = super::query("tenant coverage query")(sqlx::Error::PoolClosed);
    assert_eq!(query.code(), error_code::INTERNAL_DB_QUERY);
    assert!(query.source().is_some());

    let page = super::library_page_unavailable(sqlx::Error::PoolClosed);
    assert_eq!(page.code(), error_code::LIBRARY_DB_UNAVAILABLE);
    assert!(page.is_datastore_unavailable());
    assert!(page.source().is_some());
}

#[test]
fn provider_unavailability_is_classified_as_unavailable() {
    let unavailable = super::provider_unavailable();
    assert!(unavailable.is_datastore_unavailable());
    assert_eq!(unavailable.code(), error_code::AUTH_UNAVAILABLE);
    assert_eq!(unavailable.detail(), super::DETAIL_PROVIDER_UNAVAILABLE);
}

/// A cryptographic failure lifts through `From` and keeps its cause.
///
/// The lift exists so `?` can carry a foreign error across this crate's
/// boundary without a `map_err` at every call site — the shape
/// `docs/RUST_ERROR_STANDARD.md` requires, and the one that keeps the
/// `source()` chain intact.
#[test]
fn foreign_failures_keep_their_cause() -> Result<(), &'static str> {
    use std::error::Error as _;

    let drawn: Error = af_crypto::secret::Kek::from_hex("zz")
        .err()
        .ok_or("a two-character non-hex string unexpectedly parsed as a KEK")?
        .into();

    assert!(drawn.source().is_some(), "crypto keeps its cause");
    assert_ne!(drawn.to_string(), "");
    assert_ne!(drawn.code().as_str(), "");
    // A key that is not hex mints nothing, so the sentence must not claim an
    // identifier failed: it names the step every `af_crypto` failure shares.
    let said = drawn.to_string();
    assert!(said.contains("a cryptographic operation failed"), "{said}");
    assert!(!said.contains("minted"), "{said}");
    Ok(())
}
