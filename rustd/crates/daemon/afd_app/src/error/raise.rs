//! How a failure becomes an [`Error`]: the lifts, and the raisers that bind data.
//!
//! Split from the type itself so [`super`] holds the vocabulary — the kinds,
//! and the one table pairing each with its code and sentence — while this holds
//! the ways to produce one.

use super::{Error, ErrorKind};

// Every lift is a `From`, so `?` does the conversion at the call site and no
// `map_err` appears on a path that adds nothing (`RUST_ERROR_STANDARD` rule 2).
// `sqlx::Error` is deliberately absent: a statement failure carries WHICH
// statement, which is context only the call site knows, so it goes through
// [`query`] instead of a blanket lift.
af_core::error_lifts!(Error, ErrorKind:
    afd_db::Error => Datastore,
    afd_vault::Error => Vault,
    af_crypto::error::Error => Entropy,
    af_core::error::Error => IdentifierShape,
    serde_json::Error => HandleUnserializable,
    reqwest::Error => VendorUnreachable,
);

/// Reports a statement that failed, naming what it was doing.
///
/// The `map_err` this crate keeps, and it earns its place by ADDING the
/// operation name — a fact the driver's error cannot carry and the call site
/// alone knows (`RUST_ERROR_STANDARD` rule 3). The `sqlx::Error` is kept as the
/// `source`, never stringified into a message.
pub(crate) fn query(context: &'static str) -> impl Fn(sqlx::Error) -> Error {
    move |source| ErrorKind::Query { context, source }.into()
}

/// Reports a provider that answered the exchange and refused it.
///
/// A separate raiser from the `reqwest::Error` lift because it is a separate
/// FAILURE: a vendor that answered is reachable, and what it said is the thing
/// worth recording. See the module note on why collapsing the two would cost.
pub(crate) fn exchange_refused(status: u16) -> Error {
    ErrorKind::ExchangeRefused { status }.into()
}

/// Reports a provider whose exchange body carries no grant this build can read.
pub(crate) fn exchange_unreadable() -> Error {
    ErrorKind::GrantUnreadable.into()
}

/// Reports a vendor that refused to list the installations a token reaches.
///
/// Separate from [`exchange_refused`] because the exchange had already
/// SUCCEEDED — see [`ErrorKind::InstallationListingRefused`] on why naming the
/// wrong leg sends a reader to a credential that is working.
pub(crate) fn installation_listing_refused(status: u16) -> Error {
    ErrorKind::InstallationListingRefused { status }.into()
}

/// Reports a GitHub authorization that reaches no single installation.
///
/// `reason` is the [`crate::github::Found`] word, kept for the operator's log:
/// none, several and an unopened claim are the same sentence to the person
/// and different next moves to whoever reads the log.
pub(crate) fn installation_unresolved(reason: &'static str) -> Error {
    ErrorKind::InstallationUnresolved { reason }.into()
}

/// Reports an installation another workspace already routes.
pub(crate) fn installation_held_elsewhere() -> Error {
    ErrorKind::InstallationHeldElsewhere.into()
}

pub(crate) fn mcp_server_not_found() -> Error {
    ErrorKind::McpServerNotFound.into()
}

pub(crate) fn mcp_slug_taken() -> Error {
    ErrorKind::McpSlugTaken.into()
}

pub(crate) fn mcp_url_invalid() -> Error {
    ErrorKind::McpUrlInvalid.into()
}

pub(crate) fn mcp_secret_not_found() -> Error {
    ErrorKind::McpSecretNotFound.into()
}

pub(crate) fn mcp_probe_failed(reason: &'static str) -> Error {
    ErrorKind::McpProbeFailed { reason }.into()
}

pub(crate) fn mcp_version_conflict() -> Error {
    ErrorKind::McpVersionConflict.into()
}

pub(crate) fn mcp_invalid_input(reason: &'static str) -> Error {
    ErrorKind::McpInvalidInput { reason }.into()
}

pub(crate) fn mcp_credential_scope_required() -> Error {
    ErrorKind::McpCredentialScopeRequired.into()
}

/// One error of every kind, for tests that walk the whole surface.
///
/// The M-TEST-UTIL seam, and the same argument `afd_db::error` makes for its
/// own. The wrapped errors are real ones from their own crates rather than
/// stand-ins, because the property under test is the CHAIN: a fabricated source
/// could not catch an `Error` that repeated its own message.
///
/// # Panics
/// When a sibling crate stops refusing an input this builder relies on being
/// refused — an empty vault name, a non-hex key, an identifier that is not one,
/// an unparseable URL. That is a change in that crate's contract rather than a
/// runtime condition, and stopping here names it at the sample.
#[cfg(feature = "test-util")]
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "a sample builder whose own preconditions fail should stop the suite"
)]
pub fn one_of_each_kind() -> Vec<(&'static str, Error)> {
    let datastore = afd_db::error::missing_url(afd_db::DbRole::Default);
    let vault = afd_vault::SecretName::parse("").expect_err("an empty vault name is refused");
    let entropy =
        af_crypto::secret::Kek::from_hex("not-hex").expect_err("a non-hex key is refused");
    let shape =
        af_core::id::Uuid7::parse("not-an-identifier").expect_err("a non-identifier is refused");
    // A URL the builder rejects, so a `reqwest::Error` exists without a request
    // ever leaving the process — this suite reaches no network.
    #[expect(
        clippy::disallowed_methods,
        reason = "the client only refuses an unparseable URL and sends nothing"
    )]
    let unreachable = reqwest::Client::new()
        .get("http://[")
        .build()
        .expect_err("an unparseable URL is refused before it is sent");
    let unserializable = serde_json::from_str::<serde_json::Value>("{")
        .expect_err("a truncated JSON document is refused");

    vec![
        (
            "datastore",
            ErrorKind::Datastore { source: datastore }.into(),
        ),
        (
            "query",
            query("reading the connector row")(sqlx::Error::RowNotFound),
        ),
        ("vault", ErrorKind::Vault { source: vault }.into()),
        (
            "vault referenced",
            ErrorKind::Vault {
                source: afd_vault::error::still_referenced_sample(),
            }
            .into(),
        ),
        ("entropy", ErrorKind::Entropy { source: entropy }.into()),
        (
            "identifier shape",
            ErrorKind::IdentifierShape { source: shape }.into(),
        ),
        (
            "handle unserializable",
            ErrorKind::HandleUnserializable {
                source: unserializable,
            }
            .into(),
        ),
        (
            "vendor unreachable",
            ErrorKind::VendorUnreachable {
                source: unreachable,
            }
            .into(),
        ),
        ("exchange refused", exchange_refused(400)),
        (
            "installation listing refused",
            installation_listing_refused(403),
        ),
        ("exchange unreadable", exchange_unreadable()),
        ("grant unreadable", ErrorKind::GrantUnreadable.into()),
        (
            "installation unresolved",
            installation_unresolved("no_accessible_installation"),
        ),
        ("installation held elsewhere", installation_held_elsewhere()),
        ("mcp server not found", mcp_server_not_found()),
        ("mcp slug taken", mcp_slug_taken()),
        ("mcp url invalid", mcp_url_invalid()),
        ("mcp secret not found", mcp_secret_not_found()),
        (
            "mcp probe failed",
            mcp_probe_failed(super::detail::MCP_PROBE_TIMED_OUT),
        ),
        ("mcp version conflict", mcp_version_conflict()),
        (
            "mcp invalid input",
            mcp_invalid_input(super::detail::MCP_SLUG),
        ),
        (
            "mcp credential scope required",
            mcp_credential_scope_required(),
        ),
    ]
}
