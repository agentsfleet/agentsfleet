//! The codes that answer who a caller is, and what they may hold.
//!
//! `UZ-AUTH-*` for a credential and the device-flow login it may have come
//! from, `UZ-APIKEY-*` for the keys a tenant manages. One family in practice:
//! the login mints what the api-key surface then lists and revokes, and a
//! reader following a credential's life reads them in order.

use super::ErrorCode;

/// The principal authenticated, and is short a capability the route requires.
///
/// A 403, never a 401: the caller proved who they are and the answer is that
/// who they are is not enough, so re-authenticating cannot help and telling
/// them to would send them in a circle. The response names a scope from the
/// route's own list, because a code a caller can act on beats one they have to
/// open a ticket about.
pub const AUTH_INSUFFICIENT_SCOPE: ErrorCode = ErrorCode::declare("UZ-AUTH-022");

/// No credential was presented, or the one presented proved nothing.
///
/// `ERR_UNAUTHORIZED`. A 401, and deliberately the SAME code for a missing
/// header, a malformed one, a well-formed credential no row matches, and a
/// token whose signature does not verify. Splitting those would tell a caller
/// which guess was closer, which is the one thing an unauthenticated caller
/// must not learn.
pub const AUTH_UNAUTHORIZED: ErrorCode = ErrorCode::declare("UZ-AUTH-002");

/// The token verified, and its expiry has passed.
///
/// `ERR_TOKEN_EXPIRED`. Distinct from [`AUTH_UNAUTHORIZED`] because it IS
/// actionable and leaks nothing: the holder already proved possession of a
/// validly-signed token, and the remedy — refresh it — is different from the
/// remedy for a token that never verified.
pub const AUTH_TOKEN_EXPIRED: ErrorCode = ErrorCode::declare("UZ-AUTH-003");

/// The caller proved who they are, and this object is not theirs.
///
/// `ERR_FORBIDDEN`. Distinct from [`AUTH_INSUFFICIENT_SCOPE`] on a seam a
/// caller can act on: that one says the credential lacks a capability and
/// names which, this one says the capability is held and the OBJECT belongs
/// to somebody else. Obtaining a scope fixes the first and can never fix the
/// second.
pub const AUTH_FORBIDDEN: ErrorCode = ErrorCode::declare("UZ-AUTH-001");

/// The device-flow session id names nothing this daemon holds.
///
/// `ERR_SESSION_NOT_FOUND`. One code for "never created", "evicted by the
/// five-minute time-to-live", and "not a version 7 identifier at all" — the
/// three are indistinguishable to a caller holding an id, and telling them
/// apart would make the poll an oracle for which login sessions are live.
pub const SESSION_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-AUTH-005");

/// The device-flow session's five-minute window closed before it was redeemed.
///
/// `ERR_SESSION_EXPIRED`. Terminal, and the remedy is a fresh `agentsfleet
/// login` rather than a retry of this one.
///
/// `UZ-AUTH-011..020`, `UZ-AUTH-023`, and `UZ-AUTH-024` stay unassigned; the
/// legacy device-code and durable CLI-token flows were replaced by OIDC PKCE.
pub const SESSION_EXPIRED: ErrorCode = ErrorCode::declare("UZ-AUTH-006");

/// A credential could not be judged, because what judges it was unreachable.
///
/// `ERR_AUTH_UNAVAILABLE`. Never an authentication REJECTION, and the
/// distinction is load-bearing rather than tidy: the runner client counts
/// consecutive auth rejects toward a self-termination ceiling and resets that
/// counter on transport-class failures, so answering a Postgres blip with a
/// reject would walk a healthy fleet's runners to shutdown.
pub const AUTH_UNAVAILABLE: ErrorCode = ErrorCode::declare("UZ-AUTH-004");

/// The browser session could not be exchanged for a durable CLI credential.
///
/// Declared here because it is published (`api-reference/error-codes.mdx`) and
/// because the CLI emits it: `cli/src/commands/auth/login-exchange.ts` answers with
/// this code when the exchange fails with no server code to relay — a transport
/// failure, an expired session. This daemon does not send it on any route
/// today; the registry of record still has to know every code a client can
/// show a person, or the client is emitting a code the product cannot explain.
pub const AUTH_CLI_CREDENTIAL_EXCHANGE_FAILED: ErrorCode = ErrorCode::declare("UZ-AUTH-025");

/// A member of an account reached a route only its owner may use.
///
/// Distinct from [`AUTH_FORBIDDEN`]: the workspace IS the caller's to open, and
/// this route is not theirs to use in it. Distinct from
/// [`AUTH_INSUFFICIENT_SCOPE`]: the caller may hold the scope, and the member
/// role subtracts it inside somebody else's account. Obtaining a scope cannot
/// fix this one; only the owner can act.
pub const AUTH_OWNER_ONLY: ErrorCode = ErrorCode::declare("UZ-AUTH-026");

/// The tenant api-key resolved to a row that is no longer active.
///
/// `ERR_APIKEY_REVOKED`: the holder is told the key is dead instead of
/// retrying one that will never work again.
pub const APIKEY_REVOKED: ErrorCode = ErrorCode::declare("UZ-APIKEY-004");

/// No api-key with that id belongs to this tenant.
///
/// `ERR_APIKEY_NOT_FOUND`. The load is tenant-scoped, so a caller asking about
/// another tenant's key gets the same 404 a missing row gets — the scope IS the
/// ownership check, and distinguishing the two would make the endpoint an
/// oracle for which key identifiers exist.
pub const APIKEY_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-APIKEY-003");

/// A tenant already holds a key under that name.
///
/// `ERR_APIKEY_NAME_TAKEN`. Answered by the unique index rather than by a
/// pre-flight read: checking first would leave a window in which two concurrent
/// mints both pass and one loses at the insert anyway.
pub const APIKEY_NAME_TAKEN: ErrorCode = ErrorCode::declare("UZ-APIKEY-005");

/// The key was already revoked, so this call changed nothing.
///
/// `ERR_APIKEY_ALREADY_REVOKED`. Its own code rather than a silent success:
/// revocation is idempotent at the ROW level, and a caller still needs to know
/// whether their call was the one that did it.
pub const APIKEY_ALREADY_REVOKED: ErrorCode = ErrorCode::declare("UZ-APIKEY-006");

/// A revoked key cannot be brought back.
///
/// `ERR_APIKEY_READONLY_FIELD`. The only field this surface patches is
/// `active`, and only downward: a key whose digest may already be in somebody's
/// shell history must not become live again on one request.
pub const APIKEY_READONLY_FIELD: ErrorCode = ErrorCode::declare("UZ-APIKEY-007");

/// An active key must be revoked before it can be deleted.
///
/// `ERR_APIKEY_MUST_REVOKE_FIRST`. Two steps on purpose: revocation is the
/// reversible half — the row survives to explain itself — and a live credential
/// disappearing in one call leaves nothing to audit.
pub const APIKEY_MUST_REVOKE_FIRST: ErrorCode = ErrorCode::declare("UZ-APIKEY-008");
