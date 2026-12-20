//! One run's outbound guard: what its tools send passes here first.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::clock::Clock;
use af_secrets::{Scrub, Secret, StaticSecrets};
use af_wire::policy::ExecutionPolicy;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};

use crate::error::{Result, raise};
use crate::mint::Mint;
use crate::policy::{Draft, EgressPolicy};
use crate::sign_in::{HostSignIn, Lookup};
use crate::transport::Outbound;
use crate::vault::Vault;

/// Lock-free handle that masks both declared static secrets and runtime-minted
/// run tokens without acquiring any egress mutex.
#[derive(Debug, Clone)]
pub struct TextMask {
    static_scrub: Option<Arc<Scrub>>,
    fallback: Option<Arc<Vec<(String, Secret)>>>,
    minted: crate::MintedMask,
}

impl TextMask {
    /// Masks `text` against both runtime-minted tokens and static secrets.
    #[must_use]
    pub fn mask<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let after_minted = self.minted.mask(text);
        if let Some(scrub) = &self.static_scrub {
            return match after_minted {
                Cow::Borrowed(original) => scrub.text(original),
                Cow::Owned(clean) => match scrub.text(&clean) {
                    Cow::Borrowed(_) => Cow::Owned(clean),
                    Cow::Owned(both) => Cow::Owned(both),
                },
            };
        }
        if let Some(pairs) = &self.fallback {
            return Cow::Owned(apply_fallback_pairs(pairs, &after_minted));
        }
        after_minted
    }

    /// Masks `text` against both runtime-minted tokens and static secrets,
    /// returning `None` only if static secret compilation failed at startup.
    #[must_use]
    pub fn try_mask<'t>(&self, text: &'t str) -> Option<Cow<'t, str>> {
        let scrub = self.static_scrub.as_ref()?;
        Some(match scrub.text(text) {
            Cow::Borrowed(original) => self.minted.mask(original),
            Cow::Owned(clean) => Cow::Owned(self.minted.mask(&clean).into_owned()),
        })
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
    static_scrub: Option<Arc<Scrub>>,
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
        let static_scrub = match Scrub::new(policy) {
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
            static_scrub,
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
        let Some(scrub) = &self.static_scrub else {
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

    /// A lock-free handle masking both static policy secrets and runtime-minted tokens.
    #[must_use]
    pub fn text_mask(&self) -> TextMask {
        let fallback = self
            .static_scrub
            .is_none()
            .then(|| Arc::new(owned_fallback_pairs(self.policy)));
        TextMask {
            static_scrub: self.static_scrub.clone(),
            fallback,
            minted: self.vault.masker.clone(),
        }
    }

    /// The run's static credentials, for a tool that reads its own.
    #[must_use]
    pub fn statics(&self) -> StaticSecrets<'run> {
        EgressPolicy::new(self.policy).statics()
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
        let scrub = match &self.static_scrub {
            Some(scrub) => scrub,
            None => self.static_scrub.insert(Arc::new(
                Scrub::new(self.policy).map_err(raise::unmaskable)?,
            )),
        };
        Ok(match scrub.text(text) {
            Cow::Borrowed(original) => self.vault.mask(original),
            Cow::Owned(clean) => Cow::Owned(self.vault.mask(&clean).into_owned()),
        })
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

/// Infallible linear fallback masker used only if `AhoCorasick` construction
/// fails, so `Egress::mask` and `TextMask::mask` never fail open for static credentials.
pub(crate) fn fallback_mask(policy: &ExecutionPolicy<'_>, text: &str) -> String {
    let mut pairs: Vec<(String, af_secrets::SecretValue<'_>)> = Vec::new();
    if !policy.api_key.is_empty() {
        pairs.push((
            "«secret:llm.api_key»".to_owned(),
            af_secrets::SecretValue::Borrowed(policy.api_key.as_ref()),
        ));
    }
    for (name, value) in StaticSecrets::new(policy.secrets_map.as_ref()).values() {
        if !value.as_str().is_empty() {
            let safe_name = name.replace('\0', "\u{fffd}");
            pairs.push((format!("«secret:{safe_name}»"), value));
        }
    }
    pairs.sort_unstable_by_key(|(_, secret)| std::cmp::Reverse(secret.as_str().len()));
    let mut masked = text.to_owned();
    for (replacement, secret) in pairs {
        masked = masked.replace(secret.as_str(), &replacement);
    }
    masked.replace('\0', "\u{fffd}")
}

fn owned_fallback_pairs(policy: &ExecutionPolicy<'_>) -> Vec<(String, Secret)> {
    let mut pairs = Vec::new();
    if !policy.api_key.is_empty() {
        pairs.push((
            "«secret:llm.api_key»".to_owned(),
            Secret::new(policy.api_key.as_ref().to_owned()),
        ));
    }
    for (name, value) in StaticSecrets::new(policy.secrets_map.as_ref()).values() {
        if !value.as_str().is_empty() {
            let safe_name = name.replace('\0', "\u{fffd}");
            pairs.push((
                format!("«secret:{safe_name}»"),
                Secret::new(value.as_str().to_owned()),
            ));
        }
    }
    pairs.sort_unstable_by_key(|(_, secret)| std::cmp::Reverse(secret.expose().len()));
    pairs
}

fn apply_fallback_pairs(pairs: &[(String, Secret)], text: &str) -> String {
    let mut masked = text.to_owned();
    for (replacement, secret) in pairs {
        masked = masked.replace(secret.expose(), replacement);
    }
    masked.replace('\0', "\u{fffd}")
}

#[cfg(test)]
mod tests;
