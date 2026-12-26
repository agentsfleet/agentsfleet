//! `/v1/connectors/**` and a workspace's `/connectors/**` — what those routes
//! answer with.
//!
//! # Why these are here rather than beside their handlers
//!
//! Every one of these is a shape a client parses. A struct declared inside the
//! handler that writes it is a shape only one side can see: the dashboard
//! and the CLI generate against THIS crate, so a field renamed in a handler-
//! local struct is a silent break, while the same rename here fails a build and
//! shows up in a fixture diff. Nothing on this surface is answered with
//! `serde_json::json!` — an untyped document is a shape the compiler cannot
//! check and a generator cannot read.
//!
//! # Borrowed, like the rest of this crate
//!
//! `Cow<'a, str>` behind `#[serde(borrow)]` rather than `String`. A catalogue
//! entry's words are slices of the published row, and a connection's label is a
//! slice of a document already in memory — none of them needs a copy to be
//! written out.
//!
//! Connection labels keep the existing nullable wire field. An app reached over
//! no MCP server omits `mcp`.

use std::borrow::Cow;

use serde::Serialize;

/// What a workspace holding a landed grant is told.
///
/// The dashboard switches on this string, so it is the wire spelling and does
/// not change.
pub const STATUS_CONNECTED: &str = "connected";

/// What a workspace holding nothing is told — see [`STATUS_CONNECTED`].
pub const STATUS_NOT_CONNECTED: &str = "not_connected";

/// The wire spelling of a connector whose flow is a consent hop.
///
/// The CLI prints this and the two below as an app's kind.
pub const ARCHETYPE_OAUTH2: &str = "oauth2";

/// The wire spelling of a connector whose flow is an App installation.
pub const ARCHETYPE_APP_INSTALL: &str = "app_install";

/// The wire spelling of a connector whose flow is a vendor subscription.
pub const ARCHETYPE_SUBSCRIPTION: &str = "subscription";

// Every other field of the stored handle is the broker's business, and none of
// it belongs in a document a browser holds.
/// One provider's connection, as a status read returns it.
///
/// This response carries no access token and no expiry. It tells you whether
/// someone connected this provider, and what the connection is called.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectionView<'a> {
    /// Whether this workspace holds a landed grant — [`STATUS_CONNECTED`] or
    /// [`STATUS_NOT_CONNECTED`].
    pub status: Cow<'a, str>,
    /// What a person sees the connection called, when the grant named one.
    pub label: Option<Cow<'a, str>>,
}

/// One row of `GET …/connectors`.
///
/// No secret material and no field that could carry any: what the app is, and
/// whether it can be connected.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogueEntry<'a> {
    /// The provider's route segment, which is also its stored id.
    pub id: Cow<'a, str>,
    /// Which flow connecting it runs — see [`ARCHETYPE_OAUTH2`].
    pub archetype: Cow<'a, str>,
    /// The name a card shows.
    pub display_name: Cow<'a, str>,
    /// Short directory copy.
    pub description: Cow<'a, str>,
    /// Additional search terms.
    pub keywords: Vec<Cow<'a, str>>,
    /// True when the app takes no new connections. Existing ones keep working.
    pub retired: bool,
    /// Whether this DEPLOYMENT is set up to connect it. False for a retired app.
    pub configured: bool,
    /// Whether THIS workspace holds a landed grant for it.
    pub connected: bool,
    /// The public name of this workspace’s connection, when available.
    pub label: Option<Cow<'a, str>>,
    /// The MCP server the app is reached over. Omitted for other apps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<HostedSetup<'a>>,
}

/// `POST …/connectors/{provider}/connect` — where a person is sent to consent.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConsentRedirect<'a> {
    /// Provider authorization URL containing signed, one-time connection state.
    pub install_url: Cow<'a, str>,
}

/// Optional JSON body sent by the dashboard relay on subscription connector callbacks.
///
/// Carries the Pushover subscription user key out of the URL query string so it
/// is never captured in proxy or HTTP access logs.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectorCallbackBody {
    /// Subscription user key returned by Pushover.
    #[serde(default)]
    pub pushover_user_key: Option<String>,
    /// True when the subscriber unsubscribed at Pushover.
    #[serde(default)]
    pub pushover_unsubscribed: Option<bool>,
}

impl std::fmt::Debug for ConnectorCallbackBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectorCallbackBody")
            .field("has_pushover_user_key", &self.pushover_user_key.is_some())
            .field("pushover_unsubscribed", &self.pushover_unsubscribed)
            .finish()
    }
}

/// The provider connected successfully, but no dashboard redirect was available. The
/// connection is active; do not repeat Connect.
// The value is [`STATUS_CONNECTED`], the word a status read answers once the
// grant has landed.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Connected<'a> {
    /// Always `connected`; the same word a status read answers once the grant
    /// has landed.
    pub status: Cow<'a, str>,
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::{Connected, ConnectionView};

    /// An absent label is `null`, never a missing key.
    ///
    /// The module's no-`skip_serializing_if` rule, asserted where a client
    /// would notice it: a dashboard branching on `undefined` as well as `null`
    /// is two states for one fact.
    #[test]
    fn test_an_unlabelled_connection_still_carries_the_key() {
        let view = ConnectionView {
            status: Cow::Borrowed(super::STATUS_NOT_CONNECTED),
            label: None,
        };

        assert_eq!(
            serde_json::to_string(&view).ok().as_deref(),
            Some(r#"{"status":"not_connected","label":null}"#)
        );
    }

    /// The landing answer is the status word a later status read agrees with.
    #[test]
    fn test_a_landed_connect_answers_the_status_a_read_would() {
        let landed = Connected {
            status: Cow::Borrowed(super::STATUS_CONNECTED),
        };

        assert_eq!(
            serde_json::to_string(&landed).ok().as_deref(),
            Some(r#"{"status":"connected"}"#),
            "the dashboard switches on this word in two places; they must agree"
        );
    }

    #[test]
    fn test_callback_body_debug_redacts_pushover_user_key() {
        let body = super::ConnectorCallbackBody {
            pushover_user_key: Some("uSecretKey1234567890".to_owned()),
            pushover_unsubscribed: Some(false),
        };
        let rendered = format!("{body:?}");
        assert!(rendered.contains("has_pushover_user_key: true"));
        assert!(rendered.contains("pushover_unsubscribed: Some(false)"));
        assert!(!rendered.contains("uSecretKey1234567890"));
    }
}

/// An app's MCP server, and how to use it with an existing token.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostedSetup<'a> {
    /// Destination displayed before consent.
    pub resource: Cow<'a, str>,
    /// Optional manual token instructions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<TokenSetup<'a>>,
}

/// Public token configuration. No token values.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TokenSetup<'a> {
    /// Custom header when required. Bearer tokens omit this field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<Cow<'a, str>>,
    /// Scope and billing warning.
    pub hint: Cow<'a, str>,
    /// Whether the token is read-only.
    pub read_only: bool,
}

/// One GitHub repository visible to the organization's connected GitHub App installation.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GithubRepositoryView<'a> {
    /// Qualified repository path (`owner/name`).
    pub full_name: Cow<'a, str>,
    /// Default branch reported by GitHub (for example `main`).
    pub default_branch: Cow<'a, str>,
    /// Whether the repository is private.
    pub private: bool,
}

/// `GET /v1/tenants/me/connectors/github/repositories`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GithubRepositoriesResponse<'a> {
    /// Whether GitHub is connected for the organization.
    pub connected: bool,
    /// Authorized repositories visible to the installation.
    pub items: Vec<GithubRepositoryView<'a>>,
    /// Opaque pagination cursor for fetching the next page, or `null`.
    pub next_cursor: Option<Cow<'a, str>>,
}

/// One branch in an authorized GitHub repository.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GithubBranchView<'a> {
    /// Branch name (for example `main`, `dev`, `release/v2`).
    pub name: Cow<'a, str>,
}

/// `GET /v1/tenants/me/connectors/github/repositories/{owner}/{name}/branches`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GithubBranchesResponse<'a> {
    /// Default branch reported by GitHub for this repository, or `null` when unavailable.
    pub default_branch: Option<Cow<'a, str>>,
    /// Branches in the repository.
    pub items: Vec<GithubBranchView<'a>>,
    /// Opaque pagination cursor for fetching the next page, or `null`.
    pub next_cursor: Option<Cow<'a, str>>,
}
