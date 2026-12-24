//! What a workspace can connect to: an app this daemon has code for, or one it
//! reaches over the vendor's MCP server.
//!
//! # An enum, so no consumer holds a string that might name a connector
//!
//! The route segment is parsed into a [`Provider`] once, at the edge, and
//! everything inward takes the enum — which is what makes the archetype
//! dispatch a total match rather than a lookup that can answer nothing.
//!
//! # The ids are stored data, not a spelling
//!
//! Each id is the `{provider}` route segment, the `provider` column value in
//! `connector.installs` and `connector.apps`, and the stem of two vault keys —
//! `app-<id>` for the platform app credentials and `<id>` for the workspace's
//! own grant. Renaming one strands every row and vault key already written
//! under it.

use std::fmt;

use crate::registry::Archetype;
use crate::registry::catalogue::{App, Hosted};

/// Declares the apps this daemon has code for once: the variants,
/// [`Provider::ALL`], and the id and kind of flow each one carries.
///
/// A macro because `ALL` was a SECOND hand-written list of the same variants,
/// and the compiler cannot check a list it did not write. A variant left out of
/// it does not fail to build — every total `match` still compiles, the registry
/// arm is there, the vault keys are right — and the only symptom is
/// [`Provider::parse`] answering `None`, so the route 404s while the connector
/// looks correctly wired everywhere a reader would go looking. Enumerating an
/// enum's variants otherwise needs a derive (`strum`, `enum-iterator`) that
/// this workspace does not carry, and one list expanded three ways is cheaper
/// than the dependency.
///
/// Nothing else about these apps is here: their names, addresses and
/// permissions are rows, read by [`crate::registry::catalogue`].
macro_rules! natives {
    ($(
        $(#[doc = $doc:literal])+
        $variant:ident => id: $id:literal, flow: $archetype:ident;
    )+) => {
        /// A third party this deployment can connect a workspace to.
        ///
        /// API-key providers (Datadog, Grafana, Fly) are workspace `custom_secret`
        /// sign-ins bound to their destination host and are not connectors, so
        /// there is no `api_key` archetype.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Provider {
            /// An app reached over its vendor's MCP server, as its row lists it.
            Hosted(&'static App),
            $($(#[doc = $doc])+ $variant,)+
        }

        impl Provider {
            /// Every app with code of its own, in the order declared below —
            /// the same list the variants come from, so it cannot fall behind
            /// them.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// The route segment, column value and vault-key stem — see the
            /// module note.
            #[must_use]
            pub const fn id(self) -> &'static str {
                match self { Self::Hosted(app) => app.id.as_str(), $(Self::$variant => $id,)+ }
            }

            /// The kind of flow connecting this provider runs.
            #[must_use]
            pub const fn archetype(self) -> Archetype {
                match self {
                    Self::Hosted(_) => Archetype::Oauth2,
                    $(Self::$variant => Archetype::$archetype,)+
                }
            }
        }
    };
}

natives! {
    /// Slack, whose bot token answers mentions in a channel.
    Slack => id: "slack", flow: Oauth2;
    /// GitHub, connected as an App INSTALLATION rather than a token exchange.
    GitHub => id: "github", flow: AppInstall;
    /// Zoho Desk, whose authorization code is redeemable at one data centre.
    Zoho => id: "zoho", flow: Oauth2;
    /// Jira Cloud, over Atlassian's three-legged OAuth.
    Jira => id: "jira", flow: Oauth2;
    /// Linear.
    Linear => id: "linear", flow: Oauth2;
    /// Pushover, connected by subscription to deliver phone notifications.
    Pushover => id: "pushover", flow: Subscription;
}

impl Provider {
    /// The MCP server a hosted app is reached over; any other has none.
    #[must_use]
    pub const fn hosted(self) -> Option<&'static Hosted> {
        match self {
            Self::Hosted(app) => app.hosted(),
            _ => None,
        }
    }

    /// The app with code of its own that a route segment names, or nothing.
    ///
    /// A hosted app is known by its row alone, which [`Self::resolve_on`] reads.
    ///
    /// Exact and lower-case: `SLACK` resolves to nothing, because the segment
    /// is also a column value and a vault-key stem, and a case-insensitive
    /// parse here would store a grant under a spelling the exact-match
    /// readers never find.
    #[must_use]
    pub fn parse(segment: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|provider| provider.id() == segment)
    }

    /// The system-workspace vault key holding this provider's platform app.
    #[must_use]
    pub fn app_key(self) -> String {
        afd_vault::platform::app_key(self.id())
    }

    /// The workspace vault key this provider's grant is sealed under.
    ///
    /// The bare id: the connector handle is stored under the provider name,
    /// and the runner plane's `afd_vault::Vault::load` opens it by that name
    /// when a fleet declares the integration.
    #[must_use]
    pub const fn grant_key(self) -> &'static str {
        self.id()
    }
}

/// Renders the id, which is what every log line and error sentence names.
impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[cfg(test)]
mod tests {
    use super::Provider;

    /// Every id round-trips through the parse it is matched by.
    ///
    /// No two entries answer one segment. The enum gives that, and this pins
    /// that the parse actually reads the same string the id renders.
    #[test]
    fn every_provider_parses_from_the_id_it_renders() {
        for provider in Provider::ALL.iter().copied() {
            assert_eq!(
                Provider::parse(provider.id()),
                Some(provider),
                "`{provider}` must parse from its own id",
            );
        }
    }

    /// A segment nothing ships resolves to nothing, and so does the empty one.
    ///
    /// Both are the 404 path. The upper-case case is the one worth pinning:
    /// the id is also a stored column value, so a case-insensitive parse would
    /// let a grant be written under a spelling no reader looks for.
    #[test]
    fn an_unknown_or_miscased_segment_names_no_provider() {
        for segment in ["", "nope", "SLACK", "Slack", " slack"] {
            assert_eq!(Provider::parse(segment), None, "`{segment}` names nothing");
        }
    }

    /// The two vault keys a provider owns are distinct and derived from its id.
    ///
    /// They must not collide: the app key holds the DEPLOYMENT's client secret
    /// in the admin workspace, and the grant key holds a TENANT's token in
    /// theirs. One spelling for both would put a tenant's grant where the
    /// platform credentials are read from.
    #[test]
    fn the_two_vault_keys_of_one_provider_never_collide() {
        for provider in Provider::ALL.iter().copied() {
            let app = provider.app_key();
            assert_eq!(app, format!("app-{provider}"));
            assert_ne!(app, provider.grant_key());
        }
    }
}
