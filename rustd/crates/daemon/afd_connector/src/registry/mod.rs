//! What each provider's connect flow IS: its archetype, its endpoints, and the
//! domain its install state is signed in.
//!
//! # Two archetypes, and a new provider is data rather than code
//!
//! Adding a connector is one arm in each match below plus a parse hook, never
//! a new route or a new flow. The totality is the language's: a [`Provider`]
//! variant with no arm does not compile, and two variants cannot share a name.
//!
//! # The state domains must not collide, and that is checked
//!
//! A state's HMAC is domain-separated by [`StateBinding::domain_prefix`], and
//! its single-use nonce is stored under the provider's id. Two providers
//! sharing either would let one connector's signed state verify — and be
//! consumed — under another's callback. The suite in `registry/tests.rs`
//! enforces the distinction over every pair of variants.

use crate::provider::Provider;

/// The authorize parameter asking a provider to re-show its consent screen.
///
/// Two connectors send it, which is why it is named rather than spelled twice:
/// without it Atlassian and Zoho silently reuse an existing authorization, and
/// a person reconnecting after revoking access gets the revoked grant back.
const PARAM_PROMPT: &str = "prompt";

/// See [`PARAM_PROMPT`]. The value both connectors send.
const PROMPT_CONSENT: &str = "consent";

/// How long a connect round-trip may take before its state stops verifying.
///
/// Ten minutes is a browser journey through a provider's consent screen with
/// room for a person to read it, and it bounds how long a leaked state is
/// worth anything.
pub const STATE_TTL_SECONDS: u32 = 600;

/// The domain one provider's install state is signed and remembered in.
///
/// The nonce half of the question — whose state is this — is the provider id
/// `connector.oauth_nonces` stores beside each digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateBinding {
    /// What the HMAC is domain-separated by, so one connector's state cannot
    /// cross-verify as another's.
    pub domain_prefix: &'static str,
}

/// An OAuth 2.0 authorization-code connector's endpoints and scopes.
///
/// Data, not behaviour: [`crate::oauth`] composes the authorize URL and the
/// exchange form from one of these, and knows nothing about which provider it
/// holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Oauth2Flow {
    /// Where the browser is sent to consent.
    pub authorize_endpoint: &'static str,
    /// Where the authorization code is redeemed.
    ///
    /// The single-region answer. Zoho overrides it per callback — see
    /// [`crate::zoho`] on why the code is only redeemable at the data centre
    /// that issued it.
    pub token_endpoint: &'static str,
    /// What access is asked for, joined the way this provider's authorize
    /// endpoint reads it: Slack, Zoho and Linear use commas, Atlassian spaces.
    pub scopes: &'static str,
    /// The provider-specific authorize parameters beyond the shared five.
    ///
    /// Pairs rather than a pre-encoded tail: a raw string has to be
    /// concatenated past the encoder, so it would be the one part of the URL
    /// nothing checks. As pairs they go through the same `append_pair` as
    /// everything else and cannot carry an unescaped `&` into the query.
    pub extra_query: &'static [(&'static str, &'static str)],
    /// Whether the vendor issues a refresh token the broker re-mints from.
    pub refresh: bool,
}

/// A GitHub-App-shaped connector: an INSTALLATION, not a token exchange.
///
/// The user-authorization leg proves the person can reach the installation
/// before the callback writes its handle, which is why the two are not one
/// flow with a flag — see [`crate::github`] for the ownership check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppInstall {
    /// Where the browser is sent to authorize the person.
    pub authorize_endpoint: &'static str,
    /// Where that authorization code is redeemed for a user token.
    pub token_endpoint: &'static str,
}

/// Which flow a provider runs.
///
/// A closed enum so every consumer's `match` is exhaustive: a third archetype
/// cannot land half-wired, because every site that dispatches on this one fails
/// to compile until it says what the new one does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Archetype {
    /// Consent, then a code redeemed for a token.
    Oauth2(Oauth2Flow),
    /// An App installed on an account, proven by a user authorization.
    AppInstall(AppInstall),
}

/// The one-time exchange a provider runs before it will deliver events.
///
/// A closed enum for the reason [`Archetype`] is one: a provider whose
/// handshake this daemon has no arm for must fail to compile rather than fall
/// through to "no handshake" and go quietly unanswered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handshake {
    /// The provider sends events without proving the endpoint first.
    ///
    /// The common case, and the one a new connector most likely wants: a
    /// delivery is proven by its signature and nothing precedes it.
    None,
    /// The provider posts a body carrying a value it wants echoed back.
    ///
    /// Slack's `url_verification` is one of these, and it is not unusual —
    /// several vendors prove endpoint ownership this way, differing only in
    /// which fields carry the kind and the value. Those two names are the
    /// whole of the difference, so they are FIELDS rather than a per-provider
    /// branch.
    Echo(Echo),
}

/// Which fields carry an [`Handshake::Echo`] exchange.
///
/// Named rather than positional because all three are strings that would
/// silently swap: a `type_field`/`echo_field` transposition compiles, passes a
/// signature check, and fails only at the vendor's endpoint-verification screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Echo {
    /// The envelope field naming the delivery's kind.
    pub type_field: &'static str,
    /// The value of that field which marks this delivery as the handshake.
    pub type_value: &'static str,
    /// The field carrying the value to echo — read from the request under this
    /// name and written to the response under it too.
    pub echo_field: &'static str,
}

/// How a provider delivers events INBOUND to this deployment.
///
/// `None` from [`Provider::event_ingress`] for a provider that delivers none,
/// which is four of the five today. The signature SCHEME is deliberately not a
/// field: [`af_webhook::Scheme::for_source`] already resolves it from the
/// provider id, and a second table naming the same fact is the drift RULE UFS
/// exists to catch — a provider could be configured with one scheme and
/// verified under another, and the failure would read as a rotated secret.
/// How a provider registers and authenticates inbound webhooks.
///
/// Declared as data on [`Provider::event_ingress`] so routing, verification,
/// and Connect/Disconnect never branch on provider names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookLifecycle {
    /// One deployment-level app webhook & signing secret (Slack, Linear).
    PlatformStatic,
    /// Per-workspace webhook auto-registered via OAuth API on Connect.
    WorkspaceDynamic,
    /// Per-workspace webhook configured in the vendor Admin UI with a stored secret.
    WorkspaceManual,
}

/// Inbound webhook registration and delivery settings for a connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventIngress {
    /// What the provider does before it will send anything.
    pub handshake: Handshake,
    /// What turns a verified delivery into work. Required: a provider whose
    /// deliveries become nothing has no reason to take them.
    pub producer: EventProducer,
    /// Whether webhooks belong to the platform app or each workspace installation.
    pub lifecycle: WebhookLifecycle,
}

/// What a connector's verified deliveries become.
///
/// Named in the registry so the events route dispatches on data and never on
/// a provider's name: a second chat connector that delivers mentions is one
/// more arm returning [`EventProducer::Mention`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventProducer {
    /// A mention of the bot in a channel or direct message, answered in its thread.
    Mention,
    /// An application event (issue, comment, ticket) fanned out to subscribed
    /// fleets and answered back in the originating thread.
    AppEvent,
}

impl Provider {
    /// The flow this provider runs.
    #[must_use]
    pub const fn archetype(self) -> Archetype {
        match self {
            Self::Slack => Archetype::Oauth2(Oauth2Flow {
                authorize_endpoint: "https://slack.com/oauth/v2/authorize",
                token_endpoint: "https://slack.com/api/oauth.v2.access",
                // Receive mentions, post replies, and read public/private channel
                // threads and direct messages (`M269_002` §3).
                scopes: "app_mentions:read,chat:write,channels:history,groups:history,im:history,im:read",
                extra_query: &[],
                // A Slack bot token is long-lived, so there is nothing to
                // re-mint from and no refresh entry for the broker to hold.
                refresh: false,
            }),
            Self::GitHub => Archetype::AppInstall(AppInstall {
                // A GitHub App uses its own permissions rather than OAuth
                // scopes, which is why this carries none.
                authorize_endpoint: "https://github.com/login/oauth/authorize",
                token_endpoint: "https://github.com/login/oauth/access_token",
            }),
            Self::Zoho => Archetype::Oauth2(Oauth2Flow {
                authorize_endpoint: "https://accounts.zoho.com/oauth/v2/auth",
                token_endpoint: crate::zoho::US_TOKEN_ENDPOINT,
                scopes: "Desk.organization.READ,Desk.basic.READ,Desk.tickets.READ,Desk.tickets.WRITE,Desk.settings.WRITE",
                extra_query: &[("access_type", "offline"), (PARAM_PROMPT, PROMPT_CONSENT)],
                refresh: true,
            }),
            Self::Jira => Archetype::Oauth2(Oauth2Flow {
                authorize_endpoint: "https://auth.atlassian.com/authorize",
                token_endpoint: "https://auth.atlassian.com/oauth/token",
                // Space-delimited, which is Atlassian's spelling rather than a
                // mistake: the exchange form percent-encodes whichever the
                // provider uses.
                scopes: "read:jira-work read:jira-user write:jira-work manage:jira-webhook \
                         read:servicedesk-request write:servicedesk-request offline_access",
                extra_query: &[
                    ("audience", "api.atlassian.com"),
                    (PARAM_PROMPT, PROMPT_CONSENT),
                ],
                refresh: true,
            }),
            Self::NotionMcp => Archetype::Oauth2(Oauth2Flow {
                authorize_endpoint: "https://mcp.notion.com/authorize",
                token_endpoint: "https://mcp.notion.com/token",
                scopes: "default",
                extra_query: &[],
                refresh: true,
            }),
            Self::SentryMcp => Archetype::Oauth2(Oauth2Flow {
                authorize_endpoint: "https://mcp.sentry.dev/oauth/authorize",
                token_endpoint: "https://mcp.sentry.dev/oauth/token",
                scopes: "org:read",
                extra_query: &[],
                refresh: true,
            }),
            Self::Linear => Archetype::Oauth2(Oauth2Flow {
                authorize_endpoint: "https://linear.app/oauth/authorize",
                token_endpoint: "https://api.linear.app/oauth/token",
                scopes: "read,comments:create",
                extra_query: &[],
                refresh: true,
            }),
        }
    }

    /// How this provider delivers events to us, if it delivers any.
    ///
    /// `None` is the default answer and the honest one for four of the five:
    /// a connector this deployment only ever CALLS has no inbound surface, and
    /// the events route refuses a path naming one before it reads a header.
    ///
    /// Adding a connector that does deliver — a second chat vendor, an MCP
    /// gateway — is an arm here plus its [`af_webhook::Scheme`] entry. Neither
    /// the route, the wall, nor the handler changes, which is the same claim
    /// [`Self::archetype`] makes for the outbound half.
    #[must_use]
    pub const fn event_ingress(self) -> Option<EventIngress> {
        match self {
            // `url_verification`, per Slack's Events API. The field names are
            // Slack's wire contract and are read from here rather than spelled
            // in the handler, so a second echo-handshake vendor is data.
            Self::Slack => Some(EventIngress {
                handshake: Handshake::Echo(Echo {
                    type_field: "type",
                    type_value: "url_verification",
                    echo_field: "challenge",
                }),
                producer: EventProducer::Mention,
                lifecycle: WebhookLifecycle::PlatformStatic,
            }),
            Self::Linear => Some(EventIngress {
                handshake: Handshake::None,
                producer: EventProducer::AppEvent,
                lifecycle: WebhookLifecycle::PlatformStatic,
            }),
            Self::Jira | Self::Zoho => Some(EventIngress {
                handshake: Handshake::None,
                producer: EventProducer::AppEvent,
                lifecycle: WebhookLifecycle::WorkspaceDynamic,
            }),
            // GitHub delivers to `/v1/ingress/{provider}` — an App's events go
            // to the installation-wide surface, not to the per-workspace
            // connector one, because one App signs for every installation.
            // Hosted Notion and Sentry MCP servers are outbound-only.
            Self::GitHub | Self::NotionMcp | Self::SentryMcp => None,
        }
    }

    /// The domain this provider's install state is signed and remembered in.
    ///
    /// Fixed strings, never derived: a connect started on one daemon and
    /// completed on another, or across a deploy, must verify, and the domain
    /// is what the signature binds.
    #[must_use]
    pub const fn state_binding(self) -> StateBinding {
        match self {
            Self::Slack => StateBinding {
                domain_prefix: "slackconnect:v1:",
            },
            Self::GitHub => StateBinding {
                domain_prefix: "ghconnect:v1:",
            },
            Self::Zoho => StateBinding {
                domain_prefix: "zoho:v1:",
            },
            Self::Jira => StateBinding {
                domain_prefix: "jira:v1:",
            },
            Self::NotionMcp => StateBinding {
                domain_prefix: "notion-mcp:v1:",
            },
            Self::SentryMcp => StateBinding {
                domain_prefix: "sentry-mcp:v1:",
            },
            Self::Linear => StateBinding {
                domain_prefix: "linear:v1:",
            },
        }
    }
}

#[cfg(test)]
mod tests;
