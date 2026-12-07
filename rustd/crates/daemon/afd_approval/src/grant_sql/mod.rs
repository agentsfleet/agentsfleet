//! Every statement the GRANT half of this crate runs, and nothing else.
//!
//! Split from [`super::sql`] for the reason `afd_gate` already splits its own
//! pair: `fleet.approval_gates` records a human answering about ONE event and
//! `connector.integration_grants` records a human answering about a fleet's
//! relationship with a third party, once, for every event after it. Two
//! authorities, two statement sets, so a reader looking for the grant half does
//! not read past the gate half to find it.

/// Every grant a fleet holds, newest first, its scopes as JSON text.
///
/// Includes every grant kind and status. A name can appear under more than one
/// kind, with separate decisions and row IDs. `requested_reason` is the wire's `reason`.
///
/// `$1` fleet.
pub(crate) const SELECT_FLEET_GRANTS: &str = include_str!("select_fleet_grants.sql");

/// Revokes one grant, scoped to the workspace that holds its fleet, stamped on
/// the database clock.
///
/// Answers `(fleet_exists, revoked)` in one statement so a caller can tell
/// "no such fleet in this workspace" from "grant absent or already revoked"
/// without a separate scope round trip.
///
/// `g.status != $1` is what makes a second revoke report nothing rather than
/// re-stamping `revoked_at`, so the caller can tell "I revoked it" from
/// "it was already gone" without a read-then-write.
///
/// `$1` revoked status, `$2` grant, `$3` fleet, `$4` workspace.
pub(crate) const REVOKE_GRANT: &str = include_str!("revoke_grant.sql");

/// Ensures the grant exists before the card statement takes its snapshot.
/// Both statements run in one transaction: failure to raise rolls back the
/// grant. `$1` grant, `$2` fleet, `$3` name, `$4` grant type, `$5` status, `$6` reason.
pub(crate) const ENSURE_GRANT: &str = include_str!("ensure_grant.sql");

/// Asks a person for the grant `ENSURE_GRANT` left in place, raising at most
/// one card. Locking the grant serializes requests with its approval and its
/// revocation; the unique active reference arbitrates cards. The card carries
/// the asking turn, whose run waits on it, and lapses `$15` after the database
/// clock.
///
/// `$1` fleet, `$2` name, `$3` grant type, `$4` requested scope, `$5` pending,
/// `$6` revoked, `$7` card, `$8` workspace, `$9` action, `$10` asking turn,
/// `$11` card type, `$12` proposal, `$13` evidence, `$14` radius, `$15`
/// decision window, `$16` card status.
pub(crate) const REQUEST_GRANT: &str = include_str!("request_grant.sql");
