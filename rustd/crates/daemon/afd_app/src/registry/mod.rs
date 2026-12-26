//! What the daemon's own code does for an app, by its id: the kind of flow it
//! runs, the events it sends, and the domain its install state is signed in.
//!
//! # An app is a row, and its behaviour is an arm
//!
//! What a person reads about an app and where it signs them in is a published
//! row; see [`catalogue`]. An app reached over its vendor's MCP server needs
//! nothing else, so every match below reads it through one arm. An app with
//! code of its own is one line in [`crate::provider`], one arm in each match
//! here and a parse hook, never a new route or a new flow. The totality is the
//! language's: a [`Provider`] variant with no arm does not compile, and two
//! variants cannot share a name.
//!
//! # The state domains must not collide, and that is checked
//!
//! A state's HMAC is domain-separated by [`StateBinding::domain_prefix`], and
//! its single-use nonce is stored under the provider's id. Two providers
//! sharing either would let one connector's signed state verify — and be
//! consumed — under another's callback. The suite in `registry/tests.rs`
//! enforces the distinction over every pair of variants.

pub mod catalogue;
#[cfg(any(test, feature = "test-util"))]
pub mod test_apps;

use crate::provider::Provider;

/// How long a connect round-trip may take before its state stops verifying.
///
/// Ten minutes is a browser journey through a provider's consent screen with
/// room for a person to read it, and it bounds how long a leaked state is
/// worth anything.
// limit: AU01
pub const STATE_TTL_SECONDS: u32 = 600;

/// The domain one provider's install state is signed and remembered in.
///
/// The nonce half of the question — whose state is this — is the provider id
/// `app.oauth_nonces` stores beside each digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateBinding {
    /// What the HMAC is domain-separated by, so one connector's state cannot
    /// cross-verify as another's.
    pub domain_prefix: &'static str,
}

/// Which flow a provider runs.
///
/// A closed enum so every consumer's `match` is exhaustive: a new archetype
/// cannot land half-wired, because every site that dispatches on this one fails
/// to compile until it says what the new one does. Where each flow goes is the
/// app's published row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Archetype {
    /// Consent, then a code redeemed for a token.
    Oauth2,
    /// An App INSTALLED on an account rather than a token exchanged.
    ///
    /// The user-authorization leg proves the person can reach the installation
    /// before the callback writes its handle, which is why the two are not one
    /// flow with a flag — see [`crate::github`] for the ownership check.
    AppInstall,
    /// A vendor subscription returning a user key validated without OAuth exchange.
    Subscription,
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

/// Inbound webhook registration and delivery settings for a connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventIngress {
    /// What the provider does before it will send anything.
    pub handshake: Handshake,
    /// What turns a verified delivery into work. Required: a provider whose
    /// deliveries become nothing has no reason to take them.
    pub producer: EventProducer,
    /// Whether the provider sends a `GET` validation probe expecting `200 OK`
    /// when a webhook subscription is created (`Zoho Desk`).
    pub validation_get: bool,
    /// Renewal interval in seconds for finite-TTL dynamic webhooks (e.g. Jira
    /// Cloud's 30-day TTL renewed at 15 days), or `None` for non-expiring hooks.
    pub refresh_after_secs: Option<i64>,
}

/// What an app's verified deliveries become.
///
/// Named in the registry so the events route dispatches on data and never on
/// a provider's name: a second chat app that delivers mentions is one
/// more arm returning [`EventProducer::Mention`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventProducer {
    /// A mention of the bot in a channel or direct message, answered in its thread.
    Mention,
    /// An application event (issue, comment, ticket) fanned out to subscribed
    /// fleets and answered back in the originating thread.
    AppEvent,
    /// A GitHub App installation delivery (`ping`, pull requests, issue
    /// comments, workflow runs, check runs) fanned out to subscribed fleets
    /// and waking waiting durable tasks.
    GitHubApp,
}

impl Provider {
    /// How this provider delivers events to us, if it delivers any.
    #[must_use]
    pub const fn event_ingress(self) -> Option<EventIngress> {
        match self {
            Self::Slack => Some(EventIngress {
                handshake: Handshake::Echo(Echo {
                    type_field: "type",
                    type_value: "url_verification",
                    echo_field: "challenge",
                }),
                producer: EventProducer::Mention,
                validation_get: false,
                refresh_after_secs: None,
            }),
            Self::GitHub => Some(EventIngress {
                handshake: Handshake::None,
                producer: EventProducer::GitHubApp,
                validation_get: false,
                refresh_after_secs: None,
            }),
            Self::Linear => Some(EventIngress {
                handshake: Handshake::None,
                producer: EventProducer::AppEvent,
                validation_get: false,
                refresh_after_secs: None,
            }),
            Self::Jira => Some(EventIngress {
                handshake: Handshake::None,
                producer: EventProducer::AppEvent,
                validation_get: false,
                // Half of Atlassian's documented 30-day dynamic webhook TTL.
                refresh_after_secs: Some(15 * 24 * 3600),
            }),
            Self::Zoho => Some(EventIngress {
                handshake: Handshake::None,
                producer: EventProducer::AppEvent,
                validation_get: true,
                refresh_after_secs: None,
            }),
            Self::Hosted(_) | Self::Pushover => None,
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
            Self::Hosted(app) => StateBinding {
                domain_prefix: app.domain.as_str(),
            },
            Self::Linear => StateBinding {
                domain_prefix: "linear:v1:",
            },
            Self::Pushover => StateBinding {
                domain_prefix: "pushover:v1:",
            },
        }
    }
}

#[cfg(test)]
mod tests;
