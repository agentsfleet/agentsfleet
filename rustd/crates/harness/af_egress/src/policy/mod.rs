//! Whether one request may leave, decided before any connection exists.
//!
//! One pipeline, each step refusing with what it found: the method; HTTPS with
//! no URL userinfo; no `Host` header; the host admitted by the egress posture;
//! an address literal outside the private ranges; and — when
//! [`SignInChoice::Automatic`] is set — attaching the single sign-in bound to
//! the request's canonical host without conflicting with any caller header.

use std::fmt;

use af_secrets::RunCredentials;
use af_wire::policy::{ExecutionPolicy, HttpEgress, PACKAGE_MANAGER_DOMAINS};
use reqwest::header::HOST;
use reqwest::{Method, Url};

use crate::error::{Result, raise};
use crate::host;
use crate::resolve::blocked_literal;
use crate::sign_in::{HostSignIn, Lookup, SignInChoice};

/// Every method a tool may send.
const METHODS: [Method; 7] = [
    Method::GET,
    Method::HEAD,
    Method::POST,
    Method::PUT,
    Method::PATCH,
    Method::DELETE,
    Method::OPTIONS,
];

/// The only scheme sent.
const HTTPS: &str = "https";

/// What a tool asks to send, as the model wrote it.
pub struct Draft {
    /// The method's name.
    pub method: String,
    /// The HTTPS URL.
    pub url: String,
    /// Headers, in order.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Option<String>,
    /// Whether the guard attaches this host's sign-in.
    pub sign_in: SignInChoice,
}

impl fmt::Debug for Draft {
    /// The method and the sign-in choice only: a tool may build a body holding a
    /// credential it read for itself.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Draft")
            .field("method", &self.method)
            .field("sign_in", &self.sign_in)
            .finish_non_exhaustive()
    }
}

/// A request the policy allows, paired with the host sign-in to attach if any.
pub(crate) struct Allowed<'p> {
    pub(crate) method: Method,
    pub(crate) url: Url,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Option<String>,
    pub(crate) sign_in: Option<HostSignIn<'p>>,
}

/// One run's network policy, read where each request consults it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EgressPolicy<'p> {
    policy: &'p ExecutionPolicy<'p>,
    credentials: RunCredentials<'p>,
}

impl<'p> EgressPolicy<'p> {
    /// The egress policy `policy` describes.
    pub(crate) fn new(policy: &'p ExecutionPolicy<'p>) -> Self {
        Self {
            policy,
            credentials: RunCredentials::new(policy.secrets_map.as_ref()),
        }
    }

    /// The run's stored credentials.
    pub(crate) const fn credentials(self) -> RunCredentials<'p> {
        self.credentials
    }

    /// `draft`, allowed, or the first rule it breaks.
    #[cfg(test)]
    pub(crate) fn allow(self, draft: Draft) -> Result<Allowed<'p>> {
        let lookup = Lookup::from_policy(self.policy);
        self.allow_with_lookup(draft, &lookup)
    }

    /// `draft`, allowed against a pre-built sign-in `lookup`.
    pub(crate) fn allow_with_lookup(
        self,
        draft: Draft,
        lookup: &Lookup<'p>,
    ) -> Result<Allowed<'p>> {
        let method = sendable(&draft.method)?;
        let url = locate(&draft.url)?;
        let host = url.host_str().unwrap_or_default();
        check_headers(&draft.headers)?;
        self.listed(host)?;
        reachable(&url, host)?;
        let sign_in = Self::choose_sign_in(lookup, host, &draft.sign_in, &draft.headers)?;
        Ok(Allowed {
            method,
            url,
            headers: draft.headers,
            body: draft.body,
            sign_in,
        })
    }

    /// Whether `host` is admitted by the run's egress posture (`Public internet` or `Packages`).
    fn listed(self, host: &str) -> Result<()> {
        (self.is_public() || self.is_package_domain(host))
            .then_some(())
            .ok_or_else(|| raise::host_not_allowed(host))
    }

    pub(crate) const fn is_public(self) -> bool {
        matches!(self.policy.network_policy.http_egress, HttpEgress::Public)
    }

    fn is_package_domain(self, host: &str) -> bool {
        self.policy.network_policy.package_manager_domains
            && PACKAGE_MANAGER_DOMAINS.contains(&host)
    }

    pub(crate) fn fetch_locally(self, text: &str) -> Result<bool> {
        let url = locate(text)?;
        let host = url.host_str().unwrap_or_default();
        reachable(&url, host)?;
        self.listed(host)?;
        Ok(self.is_package_domain(host))
    }

    fn choose_sign_in(
        lookup: &Lookup<'p>,
        host: &str,
        choice: &SignInChoice,
        headers: &[(String, String)],
    ) -> Result<Option<HostSignIn<'p>>> {
        let held = lookup.held(host);
        let chosen = match (choice, held) {
            (SignInChoice::Never, _) | (SignInChoice::Automatic, []) => return Ok(None),
            (SignInChoice::Automatic, [only]) => only.clone(),
            (SignInChoice::Automatic, several) => {
                let names: Vec<&str> = several.iter().map(HostSignIn::name).collect();
                let event = "sign_in_refused";
                tracing::info!(event, host, reason = "unchosen");
                return Err(raise::sign_in_unchosen(host, &names));
            }
            (SignInChoice::Named(name), held) => held
                .iter()
                .find(|sign_in| sign_in.name().eq_ignore_ascii_case(name))
                .cloned()
                .ok_or_else(|| raise::credential_host_not_allowed(name, host))?,
        };
        if let Some(conflict) = chosen.conflict_in(headers) {
            let sign_in = chosen.name();
            let event = "sign_in_refused";
            tracing::info!(event, host, reason = "conflict", sign_in);
            return Err(raise::sign_in_conflict(conflict, host, sign_in));
        }
        Ok(Some(chosen))
    }
}

/// Parses and canonicalises `text`, requiring HTTPS and no URL userinfo.
fn locate(text: &str) -> Result<Url> {
    let url = Url::parse(text)
        .and_then(host::canonical_url)
        .map_err(raise::invalid_url)?;
    if url.scheme() != HTTPS {
        Err(raise::https_required())
    } else if !url.username().is_empty() || url.password().is_some() {
        Err(raise::userinfo_not_allowed())
    } else {
        Ok(url)
    }
}

/// Refuses the `Host` header, which HTTP derives from the request URL.
fn check_headers(headers: &[(String, String)]) -> Result<()> {
    for (name, _value) in headers {
        if name.eq_ignore_ascii_case(HOST.as_str()) {
            return Err(raise::invalid_header(name));
        }
    }
    Ok(())
}

/// The method `text` names, when a tool may send it.
fn sendable(text: &str) -> Result<Method> {
    Method::from_bytes(text.to_ascii_uppercase().as_bytes())
        .ok()
        .filter(|method| METHODS.contains(method))
        .ok_or_else(|| raise::method_not_allowed(text))
}

/// Whether an address literal stays outside the private ranges; a name is
/// checked by the resolver, after it resolves.
fn reachable(url: &Url, host: &str) -> Result<()> {
    if blocked_literal(url) {
        Err(raise::egress_denied(host))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod credential_tests;

#[cfg(test)]
#[path = "http_egress/tests.rs"]
mod http_egress_tests;
