//! The sentence each failure tells a caller, named so a suite can assert one
//! without respelling it.
//!
//! The shared sentences are `af_core::error`'s, the same constants
//! `afd_cron::error::detail` re-exports. Two planes answering one incident
//! with different prose read as two different bugs to whoever is holding the
//! page.

/// The detail every plane answers a datastore it cannot reach with.
pub(crate) use af_core::error::DETAIL_DATABASE_UNAVAILABLE as DATABASE_UNAVAILABLE;

/// The detail every plane answers a datastore that refused a query with.
pub(crate) use af_core::error::DETAIL_DATABASE_ERROR as DATABASE_ERROR;

/// The detail every plane answers an operation that did not complete with.
pub(crate) use af_core::error::DETAIL_OPERATION_FAILED as OPERATION_FAILED;

/// What a person is told when the provider could not be reached at all.
///
/// It says nothing about which leg failed, because the only thing the person
/// can act on is the same either way: nothing was connected, and trying again
/// shortly may work.
pub const VENDOR_UNREACHABLE: &str = "Token exchange did not complete in time";

/// What a person is told when the provider answered and refused.
///
/// Deliberately does not say WHICH way it failed — a spent code, a mismatched
/// redirect URI and a rotated client secret are the same sentence to whoever
/// pressed Connect, and the difference is in the operator's log rather than in
/// the answer.
pub const EXCHANGE_FAILED: &str = "Token exchange failed";

/// What a person is told when no single GitHub installation could be bound.
///
/// One sentence for none listed, several listed, a claim the token does not
/// open and an installation another workspace routes: every one of them is
/// answered by installing the App on the right account, or signing in as the
/// account that owns it, and connecting again — and which one it was is in
/// the operator's log rather than the answer.
pub const INSTALLATION_OWNERSHIP: &str = "GitHub installation ownership could not be verified";

/// What a caller is told when the vendor declined to list installations.
///
/// Names the LISTING, not the exchange: by the time this is raised the code
/// has been redeemed and a token is in hand, so telling a person their token
/// exchange failed sends them to a credential that is working.
pub const INSTALLATION_LISTING_FAILED: &str =
    "GitHub would not list the installations for this authorization";

/// What a caller is told when a Disconnect is refused because a model entry
/// still names the connection's credential.
///
/// Says what to do, because the refusal leaves the connection exactly as it
/// was: the entry goes first, then the Disconnect.
pub const GRANT_STILL_REFERENCED: &str =
    "A model entry still names this connection's credential; remove that entry, then disconnect";

/// What a caller is told when an MCP server id does not exist in this workspace.
pub const MCP_SERVER_NOT_FOUND: &str = "MCP server not found in this workspace";

/// What a caller is told when an MCP server slug already exists in this workspace.
pub const MCP_SLUG_TAKEN: &str = "An MCP server with that slug already exists in this workspace";

/// What a caller is told when an MCP endpoint URL fails HTTPS or public-host checks.
pub const MCP_URL_INVALID: &str = "MCP server endpoint URL must be a public https:// URL";

/// What a caller is told when a referenced workspace vault entry does not exist.
pub const MCP_VAULT_ENTRY_NOT_FOUND: &str = "Referenced workspace vault entry was not found";

/// What a caller is told when probing a remote MCP server fails.
pub const MCP_PROBE_FAILED: &str = "Remote MCP server did not answer initialize and tools/list";

/// What a caller is told when `If-Match` does not match the current MCP server version.
pub const MCP_VERSION_CONFLICT: &str =
    "MCP server was modified concurrently; refresh and retry with the latest ETag";

/// What a caller is told when an MCP server field fails input validation.
pub const MCP_INVALID_INPUT: &str = "Invalid MCP server configuration";

/// What a caller is told when mutating a credential-backed MCP server without vault write scope.
pub const MCP_CREDENTIAL_SCOPE_REQUIRED: &str =
    "Managing an authenticated MCP server requires vault write authority";
