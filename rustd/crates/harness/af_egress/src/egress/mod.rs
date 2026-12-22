//! One run's outbound guard: what its tools send passes here first.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::clock::Clock;
use af_secrets::{RunCredentials, Scrub, Secret};
use af_wire::policy::ExecutionPolicy;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};

use crate::error::{Result, raise};
use crate::mint::Mint;
use crate::policy::{Draft, EgressPolicy};
use crate::sign_in::{HostSignIn, Lookup};
use crate::transport::Outbound;
use crate::vault::Vault;

/// Infallible linear fallback state: secret replacements plus non-colliding
/// own markers (`«secret:...»`) so repeated masking stays idempotent.
#[derive(Debug)]
struct FallbackMask {
    pairs: Vec<(String, Secret)>,
    markers: Vec<String>,
}

/// Compiled or infallible fallback masking for declared run credentials.
#[derive(Debug, Clone)]
enum CredentialMask {
    Compiled(Arc<Scrub>),
    Fallback(Arc<FallbackMask>),
}

/// Lock-free handle that masks both declared run credentials and runtime-minted
/// run tokens without acquiring any egress mutex.
#[derive(Debug, Clone)]
pub struct TextMask {
    credentials: CredentialMask,
    minted: crate::MintedMask,
}

impl TextMask {
    /// Masks `text` against both runtime-minted tokens and declared run credentials.
    #[must_use]
    pub fn mask<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let after_minted = self.minted.mask(text);
        match &self.credentials {
            CredentialMask::Compiled(scrub) => match after_minted {
                Cow::Borrowed(original) => scrub.text(original),
                Cow::Owned(clean) => match scrub.text(&clean) {
                    Cow::Borrowed(_) => Cow::Owned(clean),
                    Cow::Owned(both) => Cow::Owned(both),
                },
            },
            CredentialMask::Fallback(fallback) => {
                Cow::Owned(apply_fallback_mask(fallback, after_minted.as_ref()))
            }
        }
    }

    /// Masks `text`, keeping the allocation unchanged when nothing matched.
    #[must_use]
    pub fn mask_owned(&self, text: String) -> String {
        match self.mask(&text) {
            Cow::Owned(masked) => masked,
            Cow::Borrowed(_) => text,
        }
    }
}

/// What every call of one run sends through.
#[derive(Debug)]
pub struct Egress<'run> {
    run_id: &'run str,
    policy: &'run ExecutionPolicy<'run>,
    credential_scrub: Option<Arc<Scrub>>,
    lookup: Lookup<'run>,
    vault: Vault<'run>,
}

impl<'run> Egress<'run> {
    /// The guard for run `run_id` under `policy`, minting through
    /// `mint`, its minted tokens expiring against `clock`.
    #[must_use]
    pub fn new(
        run_id: &'run str,
        policy: &'run ExecutionPolicy<'run>,
        mint: &'run dyn Mint,
        clock: &'run dyn Clock,
    ) -> Self {
        let credential_scrub = match Scrub::new(policy) {
            Ok(scrub) => Some(Arc::new(scrub)),
            Err(err) => {
                let reason = err.to_string();
                let (error_code, event) = (
                    af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(),
                    &"egress_static_scrub_build_failed",
                );
                tracing::error!(error_code, run_id, reason, event);
                None
            }
        };
        let lookup = Lookup::from_policy(policy);
        Self {
            run_id,
            policy,
            credential_scrub,
            lookup,
            vault: Vault::new(run_id, mint, clock),
        }
    }

    /// `draft`, allowed and with its host sign-in attached, ready for a
    /// transport.
    ///
    /// # Errors
    /// The policy refuses the request, a caller header collides with the host's
    /// sign-in, or the daemon would not mint the connected app's bearer token.
    pub async fn prepare(&mut self, draft: Draft) -> Result<Outbound> {
        let allowed = EgressPolicy::new(self.policy).allow_with_lookup(draft, &self.lookup)?;
        let headers = self.headers(allowed.headers, allowed.sign_in).await?;
        Ok(Outbound {
            method: allowed.method,
            url: allowed.url,
            headers,
            body: allowed.body,
            discard_redirect_body: false,
        })
    }

    /// Whether this run already holds the secret or connected app `name`.
    #[must_use]
    pub fn holds(&self, name: &str) -> bool {
        self.lookup.holds(name)
    }

    /// The run this guard belongs to, for the lines its tools log.
    #[must_use]
    pub const fn run_id(&self) -> &'run str {
        self.run_id
    }

    /// `text` with every static secret (including derived sign-in values) and
    /// every token this run minted masked.
    #[must_use]
    pub fn mask<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let after_minted = self.vault.mask(text);
        let Some(scrub) = &self.credential_scrub else {
            return Cow::Owned(fallback_mask(self.policy, after_minted.as_ref()));
        };
        match after_minted {
            Cow::Borrowed(original) => scrub.text(original),
            Cow::Owned(clean) => match scrub.text(&clean) {
                Cow::Borrowed(_) => Cow::Owned(clean),
                Cow::Owned(both) => Cow::Owned(both),
            },
        }
    }

    /// A handle for synchronous activity observers to mask freshly minted credentials.
    #[must_use]
    pub fn minted_mask(&self) -> crate::MintedMask {
        self.vault.masker.clone()
    }

    /// A lock-free handle masking both declared run credentials and runtime-minted tokens.
    #[must_use]
    pub fn text_mask(&self) -> TextMask {
        let credentials = self.credential_scrub.as_ref().map_or_else(
            || CredentialMask::Fallback(Arc::new(build_fallback_mask(self.policy))),
            |scrub| CredentialMask::Compiled(Arc::clone(scrub)),
        );
        TextMask {
            credentials,
            minted: self.vault.masker.clone(),
        }
    }

    /// The run's declared credentials, for a tool that reads its own.
    #[must_use]
    pub fn credentials(&self) -> RunCredentials<'run> {
        EgressPolicy::new(self.policy).credentials()
    }

    /// Whether this fleet permits vendor-backed web tools.
    #[must_use]
    pub fn public_web(&self) -> bool {
        EgressPolicy::new(self.policy).is_public()
    }

    /// Checks the read against network and origin policy and chooses a local
    /// GET for an explicitly named host. A public unlisted host uses extract.
    ///
    /// # Errors
    /// URL, destination, origin, or fleet policy refuses the read.
    pub fn fetch_locally(&self, url: &str) -> Result<bool> {
        EgressPolicy::new(self.policy).fetch_locally(url)
    }

    /// Mask declared and minted secrets before a vendor sees input or the tool
    /// returns results. A borrowed value requires no redaction.
    ///
    /// # Errors
    /// The run's secret matcher could not be built.
    pub fn web_text<'t>(&mut self, text: &'t str) -> Result<Cow<'t, str>> {
        Ok(self.mask(text))
    }

    /// The written headers plus any chosen host sign-in headers, with every
    /// sign-in header marked sensitive so no `Debug` of the map prints it.
    async fn headers(
        &mut self,
        written: Vec<(String, String)>,
        chosen: Option<HostSignIn<'_>>,
    ) -> Result<HeaderMap> {
        let mut headers = HeaderMap::with_capacity(written.len() + usize::from(chosen.is_some()));
        for (name, value) in written {
            let header = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_invalid| raise::invalid_header(&name))?;
            let mut sent =
                HeaderValue::from_str(&value).map_err(|_invalid| raise::invalid_header(&name))?;
            if header == AUTHORIZATION {
                sent.set_sensitive(true);
            }
            headers.append(header, sent);
        }
        if let Some(sign_in) = chosen {
            for (name, value) in self.vault.sign_in_headers(&sign_in).await? {
                let header = HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_invalid| raise::invalid_header(&name))?;
                let mut sent = HeaderValue::from_str(value.expose())
                    .map_err(|_invalid| raise::invalid_header(&name))?;
                sent.set_sensitive(true);
                headers.append(header, sent);
            }
        }
        Ok(headers)
    }
}

/// Collects static policy secrets and collision-checked own markers in
/// descending length order for infallible fallback masking.
fn build_fallback_mask(policy: &ExecutionPolicy<'_>) -> FallbackMask {
    let mut pairs: Vec<(String, Secret)> = Vec::new();
    if !policy.api_key.is_empty() {
        pairs.push((
            "«secret:llm.api_key»".to_owned(),
            Secret::new(policy.api_key.as_ref().to_owned()),
        ));
    }
    for (name, value) in RunCredentials::new(policy.secrets_map.as_ref()).values() {
        if !value.as_str().is_empty() {
            let safe_name = name.replace('\0', "\u{fffd}");
            pairs.push((
                format!("«secret:{safe_name}»"),
                Secret::new(value.as_str().to_owned()),
            ));
        }
    }
    pairs.sort_unstable_by_key(|(_, secret)| std::cmp::Reverse(secret.expose().len()));
    let mut markers: Vec<String> = Vec::new();
    let candidate_markers = pairs.iter().map(|(m, _)| m.clone()).chain(
        policy
            .mintable
            .iter()
            .map(|m| format!("«secret:{}.token»", m.name.replace('\0', "\u{fffd}"))),
    );
    for marker in candidate_markers {
        let collides = pairs.iter().any(|(_, secret)| {
            let value = secret.expose();
            value == marker.as_str()
                || (value.contains('»')
                    && marker
                        .char_indices()
                        .skip(1)
                        .any(|(idx, _)| value.starts_with(&marker[idx..])))
        });
        if !collides && !markers.iter().any(|existing| existing == &marker) {
            markers.push(marker);
        }
    }
    markers.sort_unstable_by_key(|marker| std::cmp::Reverse(marker.len()));
    FallbackMask { pairs, markers }
}

/// Single-pass leftmost-longest replacement over `text` that skips own
/// `«secret:…»` markers before masking fallback secrets and NUL.
fn apply_fallback_mask(fallback: &FallbackMask, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(rest) = text.get(cursor..).filter(|rest| !rest.is_empty()) {
        if let Some(marker) = fallback
            .markers
            .iter()
            .find(|m| rest.starts_with(m.as_str()))
        {
            out.push_str(marker);
            cursor += marker.len();
        } else if let Some((replacement, secret)) = fallback
            .pairs
            .iter()
            .find(|(_, secret)| !secret.expose().is_empty() && rest.starts_with(secret.expose()))
        {
            out.push_str(replacement);
            cursor += secret.expose().len();
        } else if let Some(ch) = rest.chars().next() {
            out.push(if ch == '\0' { '\u{fffd}' } else { ch });
            cursor += ch.len_utf8();
        }
    }
    out
}

/// Infallible linear fallback masker used only if `AhoCorasick` construction
/// fails, so `Egress::mask` and `TextMask::mask` never fail open for static
/// credentials.
pub(crate) fn fallback_mask(policy: &ExecutionPolicy<'_>, text: &str) -> String {
    let fallback = build_fallback_mask(policy);
    apply_fallback_mask(&fallback, text)
}

#[cfg(test)]
mod mask_tests;
#[cfg(test)]
mod tests;
