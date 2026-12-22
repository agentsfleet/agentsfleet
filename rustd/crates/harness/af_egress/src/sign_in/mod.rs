//! Host-keyed sign-in lookup for one run.
//!
//! Each canonical host maps to at most one sign-in:
//! - Connected apps (`ExecutionPolicy::mintable`) claim every canonical entry in
//!   their `allowed_hosts` as a bearer token minted on first use.
//! - Static `custom_secret` rows in `ExecutionPolicy::secrets_map` that parse as
//!   a valid [`af_secrets::SignIn`] with a `host` claim that canonical host.
//! - If a connected app and a static secret ever claim the same host (for
//!   instance after a release widens a connector's host list), the connected app
//!   wins, the static secret is not attached, and a warning event is logged.

use std::collections::BTreeMap;

use af_secrets::SignIn;
use af_wire::policy::ExecutionPolicy;

use crate::host;

/// Whether a request may have the run's host sign-in attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInChoice {
    /// Attach the single sign-in bound to the request's canonical host, if any.
    Automatic,
    /// Never attach a sign-in (used by `web_fetch`, browser, MCP connect, and
    /// cross-origin redirect continuations).
    Never,
}

/// One host's resolved sign-in source.
#[derive(Debug, Clone)]
pub(crate) enum HostSignIn<'p> {
    /// A connected app whose bearer token is minted on first use.
    Mintable { name: &'p str, integration: &'p str },
    /// A static `custom_secret` parsed into one of the three sign-in shapes.
    Static { name: &'p str, sign_in: SignIn },
}

impl<'p> HostSignIn<'p> {
    /// The sign-in's name for refusal sentences and logs (never a secret value).
    pub(crate) const fn name(&self) -> &'p str {
        match self {
            Self::Mintable { name, .. } | Self::Static { name, .. } => name,
        }
    }

    /// Returns the first header name in `request_headers` that conflicts
    /// case-insensitively with any header this sign-in attaches.
    pub(crate) fn conflict_in<'h>(
        &self,
        request_headers: &'h [(String, String)],
    ) -> Option<&'h str> {
        match self {
            Self::Mintable { .. } => request_headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
                .map(|(name, _)| name.as_str()),
            Self::Static { sign_in, .. } => {
                let bound = sign_in.header_names_lower();
                request_headers
                    .iter()
                    .find(|(name, _)| bound.iter().any(|b| name.eq_ignore_ascii_case(b)))
                    .map(|(name, _)| name.as_str())
            }
        }
    }
}

/// Deterministic canonical-host lookup for one run.
#[derive(Debug)]
pub(crate) struct Lookup<'p> {
    by_host: BTreeMap<String, HostSignIn<'p>>,
}

impl<'p> Lookup<'p> {
    /// Builds the host → sign-in table from `policy`.
    ///
    /// Connections claim their `allowed_hosts` first so a connection always wins
    /// over a static `custom_secret` on the same host.
    pub(crate) fn from_policy(policy: &'p ExecutionPolicy<'p>) -> Self {
        let mut by_host: BTreeMap<String, HostSignIn<'p>> = BTreeMap::new();

        for mintable in &policy.mintable {
            for raw_host in &mintable.allowed_hosts {
                let Some(canonical) = host::canonical_host(raw_host) else {
                    continue;
                };
                by_host.entry(canonical).or_insert(HostSignIn::Mintable {
                    name: mintable.name.as_ref(),
                    integration: mintable.integration.as_ref(),
                });
            }
        }

        if let Some(map) = policy
            .secrets_map
            .as_ref()
            .and_then(serde_json::Value::as_object)
        {
            for (name, value) in map {
                let Some(fields) = value.as_object() else {
                    continue;
                };
                let Ok(sign_in) = SignIn::parse(fields) else {
                    continue;
                };
                let Some(canonical) = sign_in.host() else {
                    continue;
                };
                if let Some(existing) = by_host.get(canonical) {
                    let existing_name = existing.name();
                    let secret_name = name.as_str();
                    tracing::warn!(
                        event = "sign_in_host_collision",
                        host = canonical,
                        winner = existing_name,
                        omitted = secret_name,
                        "omitting custom_secret sign-in because host is already claimed"
                    );
                    continue;
                }
                by_host.insert(
                    canonical.to_owned(),
                    HostSignIn::Static {
                        name: name.as_str(),
                        sign_in,
                    },
                );
            }
        }

        Self { by_host }
    }

    /// Whether this run holds a sign-in named `name`.
    pub(crate) fn holds(&self, name: &str) -> bool {
        self.by_host
            .values()
            .any(|held| held.name().eq_ignore_ascii_case(name))
    }

    /// Returns the sign-in bound to `canonical_host`, if any.
    pub(crate) fn get(&self, canonical_host: &str) -> Option<&HostSignIn<'p>> {
        let lookup = host::canonical_host(canonical_host)?;
        self.by_host.get(&lookup)
    }
}

#[cfg(test)]
mod tests;
