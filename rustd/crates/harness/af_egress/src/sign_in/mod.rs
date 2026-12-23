//! Host-keyed sign-in lookup for one run.
//!
//! Each canonical host maps to every sign-in that reaches it:
//! - Connected apps (`ExecutionPolicy::mintable`) claim every canonical entry in
//!   their `allowed_hosts` as a bearer token minted on first use.
//! - Static `custom_secret` rows in `ExecutionPolicy::secrets_map` that parse as
//!   a valid [`af_secrets::SignIn`] with a `host` claim that canonical host.
//!
//! A host with one sign-in is signed in automatically. A host with several
//! (two accounts of one service, or a connected app beside a saved token) is
//! signed in only by the one a request names.

use std::collections::BTreeMap;

use af_secrets::SignIn;
use af_wire::policy::ExecutionPolicy;

use crate::host;

/// Whether a request may have the run's host sign-in attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInChoice {
    /// Attach the single sign-in bound to the request's canonical host, if any.
    Automatic,
    /// Attach the sign-in of this name, which must reach the request's host.
    Named(String),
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
    by_host: BTreeMap<String, Vec<HostSignIn<'p>>>,
}

impl<'p> Lookup<'p> {
    /// Builds the host → sign-ins table from `policy`, connections first.
    pub(crate) fn from_policy(policy: &'p ExecutionPolicy<'p>) -> Self {
        let mut by_host: BTreeMap<String, Vec<HostSignIn<'p>>> = BTreeMap::new();

        for mintable in &policy.mintable {
            for raw_host in &mintable.allowed_hosts {
                let Some(canonical) = host::canonical_host(raw_host) else {
                    continue;
                };
                by_host
                    .entry(canonical)
                    .or_default()
                    .push(HostSignIn::Mintable {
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
                by_host
                    .entry(canonical.to_owned())
                    .or_default()
                    .push(HostSignIn::Static {
                        name: name.as_str(),
                        sign_in,
                    });
            }
        }

        Self { by_host }
    }

    /// Whether this run holds a static host-bound secret named `name`.
    ///
    /// Mintable workspace apps (`github`, `linear`, `jira`, `zoho`) are checked
    /// live against `fleet.access_restrictions` on every daemon mint, so they
    /// are deliberately excluded here: if restricted mid-run, `request_access`
    /// must reach the daemon to raise a restore card instead of short-circuiting.
    pub(crate) fn holds(&self, name: &str) -> bool {
        self.by_host
            .values()
            .flatten()
            .any(|held| matches!(held, HostSignIn::Static { name: held, .. } if *held == name))
    }

    /// Every sign-in that reaches `canonical_host`, connections first.
    pub(crate) fn held(&self, canonical_host: &str) -> &[HostSignIn<'p>] {
        host::canonical_host(canonical_host)
            .and_then(|lookup| self.by_host.get(&lookup))
            .map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests;
