//! Where a sign-in's header values come from, for one run.
//!
//! A static sign-in is read from `secrets_map` through `af_secrets::SignIn`. A
//! mintable connection is minted through the daemon the first time a request
//! needs it and kept until shortly before it expires, so three calls needing
//! `github` mint once. The cache is a plain map the run owns: a run's calls run
//! one after another, lent the run by `&mut`, so no two can race to mint and no
//! lock is needed.
//!
//! Every minted token joins one masker, built with the same [`Scrub`] the loop
//! applies, so a response echoing a token reads `«secret:NAME.token»` before
//! any tool hands it on.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use af_core::clock::{self, Clock};
use af_secrets::{FIELD_TOKEN, Scrub, Secret};

use crate::error::{Result, raise};
use crate::mint::{Mint, Minted};
use crate::sign_in::HostSignIn;

/// How long before its expiry a minted token is minted again, so a request
/// never leaves carrying a token the daemon is about to stop honouring.
const REFRESH_MARGIN: Duration = Duration::from_secs(30);

/// The event a mint logs under.
const EVENT_CREDENTIAL_MINTED: &str = "credential_minted";

/// Read-only access to the mask for every credential minted in this run.
/// Observers can take a snapshot without waiting for an outstanding mint.
#[derive(Clone, Default, Debug)]
pub struct MintedMask(Arc<RwLock<Option<Arc<Scrub>>>>);

impl MintedMask {
    /// Builds a masker pre-populated with `scrub`, for unit tests outside `af_egress`.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn from_scrub(scrub: Scrub) -> Self {
        Self(Arc::new(RwLock::new(Some(Arc::new(scrub)))))
    }

    /// The current matcher, including all retired credentials, or none before the first mint.
    #[must_use]
    pub fn snapshot(&self) -> Option<Arc<Scrub>> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Masks `text` against every credential minted so far in this run.
    #[must_use]
    pub fn mask<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let Some(scrub) = self.snapshot() else {
            return Cow::Borrowed(text);
        };
        match scrub.text(text) {
            Cow::Borrowed(_) => Cow::Borrowed(text),
            Cow::Owned(masked) => Cow::Owned(masked),
        }
    }
}

/// One run's credentials.
#[derive(Debug)]
pub(crate) struct Vault<'run> {
    run_id: &'run str,
    mint: &'run dyn Mint,
    clock: &'run dyn Clock,
    minted: HashMap<String, Minted>,
    /// Tokens a re-mint replaced. The upstream may honour one until it
    /// expires, so the masker keeps every token this run was handed.
    retired: Vec<(String, Minted)>,
    /// Masks every minted token; `None` until the first mint.
    pub(crate) masker: MintedMask,
}

impl<'run> Vault<'run> {
    /// Run `run_id`'s vault, minting through `mint`, its tokens expiring
    /// against `clock`.
    pub(crate) fn new(run_id: &'run str, mint: &'run dyn Mint, clock: &'run dyn Clock) -> Self {
        Self {
            run_id,
            mint,
            clock,
            minted: HashMap::new(),
            retired: Vec::new(),
            masker: MintedMask::default(),
        }
    }

    /// Resolves the HTTP `(name, secret value)` headers to attach for `chosen`,
    /// minting once when `chosen` is a connected app.
    pub(crate) async fn sign_in_headers(
        &mut self,
        chosen: &HostSignIn<'_>,
    ) -> Result<Vec<(String, Secret)>> {
        match chosen {
            HostSignIn::Mintable { name, integration } => {
                let bearer = self.hold_bearer(name, integration).await?;
                Ok(vec![("authorization".to_owned(), bearer)])
            }
            HostSignIn::Static { sign_in, .. } => {
                let pairs = sign_in.headers();
                Ok(pairs
                    .into_iter()
                    .map(|(name, value)| (name, Secret::new(value)))
                    .collect())
            }
        }
    }

    /// `text` with every minted token masked.
    pub(crate) fn mask<'t>(&self, text: &'t str) -> Cow<'t, str> {
        self.masker
            .snapshot()
            .map_or(Cow::Borrowed(text), |masker| masker.text(text))
    }

    /// Makes sure a fresh token for `name` is held, minting one if not, and returns its Bearer header value.
    async fn hold_bearer(&mut self, name: &str, integration: &str) -> Result<Secret> {
        let needed_until = clock::after(self.clock.now(), REFRESH_MARGIN);
        if let Some(held) = self
            .minted
            .get(name)
            .filter(|held| needed_until < held.expires_at())
        {
            return Ok(Secret::new(format!("Bearer {}", held.expose())));
        }
        let minted = self.mint.mint(integration).await?;
        // The masker is built before the token is held: a token nothing can
        // mask is never kept, so no later call sends it. It covers the token
        // this one replaces and every one replaced before it.
        let masker = Scrub::of(
            self.minted
                .iter()
                .chain(self.retired.iter().map(|(held, minted)| (held, minted)))
                .map(|(held, minted)| (held.as_str(), minted.expose()))
                .chain([(name, minted.expose())])
                .map(|(held, token)| (format!("{held}.{FIELD_TOKEN}"), token)),
        )
        .map_err(raise::unmaskable)?;
        let bearer = Secret::new(format!("Bearer {}", minted.expose()));
        let expires_at = minted.expires_at();
        let run_id = self.run_id;
        let event = EVENT_CREDENTIAL_MINTED;
        tracing::info!(run_id, integration, %expires_at, event);
        if let Some(replaced) = self.minted.insert(name.to_owned(), minted) {
            self.retired.push((name.to_owned(), replaced));
        }
        *self
            .masker
            .0
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(masker));
        Ok(bearer)
    }
}

#[cfg(test)]
mod tests;
