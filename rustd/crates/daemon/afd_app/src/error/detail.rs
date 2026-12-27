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
pub const MCP_URL_INVALID: &str =
    "Endpoint URL must be a public https:// address of at most 1,048,576 characters";

/// What a caller is told when a referenced workspace vault entry does not exist.
pub const MCP_VAULT_ENTRY_NOT_FOUND: &str = "Referenced workspace vault entry was not found";

/// What a caller is told when `If-Match` does not match the current MCP server version.
pub const MCP_VERSION_CONFLICT: &str =
    "MCP server was modified concurrently; refresh and retry with the latest ETag";

/// What a caller is told when mutating a credential-backed MCP server without vault write scope.
pub const MCP_CREDENTIAL_SCOPE_REQUIRED: &str =
    "Managing an authenticated MCP server requires vault write authority";

/// What a caller is told about an MCP server's short name.
pub const MCP_SLUG: &str =
    "Slug must be 1 to 64 lowercase letters, digits or hyphens, with no hyphen at either end";

/// What a caller is told about an MCP server's display name.
pub const MCP_DISPLAY_NAME: &str = "Display name must be 1 to 1,048,576 characters";

/// What a caller is told about how an MCP server is signed in to.
pub const MCP_AUTH_KIND: &str = "Authentication must be none, bearer_secret or header_secret";

/// What a caller is told when an inline MCP token cannot be sent in an HTTP header.
pub const MCP_TOKEN_INVALID: &str = "MCP token must be a valid HTTP header value";

/// What a caller is told about the header an MCP server's secret is sent in.
pub const MCP_AUTH_HEADER: &str = "Header name must be an HTTP header name other than Host";

/// What a caller is told when a server that needs no sign-in supplies a token or
/// a header.
pub const MCP_NO_AUTH_FIELDS: &str =
    "A server with no authentication takes no token and no header name";

/// What a caller is told when a bearer token's server names a header.
pub const MCP_BEARER_HEADER: &str =
    "A bearer token is sent in the Authorization header, so leave the header name out";

/// What a caller is told when a custom header's server names none.
pub const MCP_HEADER_REQUIRED: &str = "Enter the name of the header the token is sent in";

// What a caller is told when an MCP server could not be probed, or its token
// not refreshed: a fixed sentence each, never the server's own words.

/// The server did not answer a probe's request.
pub(crate) const MCP_PROBE_UNREACHABLE: &str = "MCP server unreachable or timed out";

/// The server answered a probe with a status other than success.
pub(crate) const MCP_PROBE_REJECTED: &str = "MCP server rejected the request";

/// The connection ended inside the server's answer.
pub(crate) const MCP_PROBE_BODY_UNREAD: &str = "MCP response body could not be read";

/// The server's answers passed the most one probe reads.
pub(crate) const MCP_PROBE_TOO_LONG: &str = "MCP server sent more than 32 MiB";

/// The server answered another call, or an error.
pub(crate) const MCP_PROBE_RPC_FAILED: &str = "MCP server returned an unsuccessful RPC response";

/// The server named no protocol version.
pub(crate) const MCP_PROBE_NO_VERSION: &str = "MCP protocol negotiation failed";

/// The server's list of tools never ends.
pub(crate) const MCP_PROBE_PAGE_REPEATED: &str = "MCP server repeated a page of its tool list";

/// This deployment holds no OAuth application for the provider.
pub(crate) const MCP_OAUTH_APP_UNAVAILABLE: &str = "OAuth application is unavailable";

/// The sealed credential the server is signed in with holds no token.
pub(crate) const MCP_SECRET_HAS_NO_TOKEN: &str = "MCP credential has no token field";

/// The name of the server's host was not resolved in time.
pub(crate) const MCP_PROBE_LOOKUP_TIMED_OUT: &str = "MCP host DNS lookup timed out";

/// The name of the server's host could not be resolved.
pub(crate) const MCP_PROBE_LOOKUP_FAILED: &str = "MCP host DNS lookup failed";

/// The name of the server's host has no address.
pub(crate) const MCP_PROBE_NO_ADDRESS: &str = "MCP host resolved to no address";

/// The client for a probe could not be built.
pub(crate) const MCP_PROBE_NO_TRANSPORT: &str = "Cannot open the MCP transport";

/// The whole probe took longer than it may.
pub(crate) const MCP_PROBE_TIMED_OUT: &str = "MCP probe timed out";

/// The secret holds a byte a header cannot carry.
pub(crate) const MCP_PROBE_CREDENTIAL_INVALID: &str = "MCP auth credential is not valid HTTP";

/// The server is stored without the header its secret is sent in.
pub(crate) const MCP_PROBE_NO_HEADER_NAME: &str = "MCP header_secret missing header name";

/// The stored header name is no HTTP header name.
pub(crate) const MCP_PROBE_HEADER_INVALID: &str = "MCP auth header name is invalid";

/// The server's answer is not text.
pub(crate) const MCP_PROBE_NOT_TEXT: &str = "MCP response was not valid UTF-8";

/// The server's stream held no answer.
pub(crate) const MCP_PROBE_EMPTY_STREAM: &str =
    "MCP event-stream reply carried no JSON-RPC payload";

/// The server's answer is not JSON-RPC.
pub(crate) const MCP_PROBE_NOT_RPC: &str = "MCP response was not valid JSON-RPC";

/// The server's list of tools is not a list.
pub(crate) const MCP_PROBE_NO_TOOLS: &str = "MCP tools/list returned no tools array";

/// The end of a token refresh's lease is past the calendar.
pub(crate) const MCP_REFRESH_LEASE_INVALID: &str = "Invalid refresh lease interval";

/// Another call is still refreshing the provider's token.
pub(crate) const MCP_REFRESH_IN_PROGRESS: &str = "Token refresh still in progress";

/// The provider's token was not refreshed in time.
pub(crate) const MCP_REFRESH_TIMED_OUT: &str = "Token refresh timed out";

/// The provider did not answer a token refresh.
pub(crate) const MCP_OAUTH_UNREACHABLE: &str = "OAuth provider unavailable";

/// The provider no longer takes the stored sign-in.
pub(crate) const MCP_SIGN_IN_AGAIN: &str = "Sign in to this provider again";
