//! Reading a key set over the network.
//!
//! Fetching the key set and resolving its URL from the issuer. The only file in
//! this crate that opens a socket.
//!
//! # One code path decides the URL
//!
//! A runtime loader and a `doctor` command that derived the URL separately
//! could test a different endpoint than the daemon fetched — the issuer/key-set
//! drift bug class. [`jwks_url`] is the single resolver for that reason.

use af_core::error_code;
use afd_auth::verifier::VerifyError;

use crate::Result;
use crate::capped::{CapBreak, read_capped};
use crate::jwks::source::KeySetSource;

/// Maximum JWKS response payload accepted from the identity provider (64 KiB).
const JWKS_MAX_RESPONSE_BYTES: usize = 64 * 1024;
const INITIAL_BODY_BYTES: usize = 4 * 1024;

/// Appended to an issuer to form its key-set endpoint.
///
/// The `OpenID` Connect convention for publishing signing keys.
const WELL_KNOWN_SUFFIX: &str = "/.well-known/jwks.json";

/// Whitespace trimmed from a configured issuer or override.
const TRIMMED: [char; 4] = [' ', '\t', '\r', '\n'];

/// Resolves the endpoint to fetch, from an optional override and an issuer.
///
/// An explicit, non-empty override wins and is returned trimmed — a padded
/// value in an environment file is a configuration typo, not a dead URL.
/// Otherwise the issuer is trimmed, stripped of EVERY trailing slash, and given
/// the well-known suffix; a doubled slash in the path 404s at real providers.
///
/// Returns `None` when neither yields a URL, which is how a deployment says it
/// has no identity provider.
#[must_use]
pub fn jwks_url(override_url: Option<&str>, issuer: Option<&str>) -> Option<String> {
    if let Some(explicit) = override_url.map(|raw| raw.trim_matches(TRIMMED))
        && !explicit.is_empty()
    {
        return Some(explicit.to_owned());
    }
    let base = issuer?.trim_matches(TRIMMED).trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    Some(format!("{base}{WELL_KNOWN_SUFFIX}"))
}

/// Fetches a key set over HTTPS.
pub struct HttpKeySet {
    client: reqwest::Client,
    url: String,
}

impl std::fmt::Debug for HttpKeySet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpKeySet")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

impl HttpKeySet {
    /// Builds a fetcher for `url`.
    ///
    /// # Errors
    /// [`VerifyError::KeySetUnavailable`] when a client cannot be constructed.
    pub fn new(
        url: impl Into<String>,
        timeout: std::time::Duration,
        transport: &crate::Transport,
    ) -> Result<Self, VerifyError> {
        let client = transport
            .builder(timeout)
            .build()
            .map_err(|_unbuildable| VerifyError::KeySetUnavailable)?;
        Ok(Self {
            client,
            url: url.into(),
        })
    }

    /// The endpoint this fetcher reads, for a boot diagnostic.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl KeySetSource for HttpKeySet {
    async fn fetch(&self) -> Result<Vec<u8>, VerifyError> {
        let response = self.client.get(&self.url).send().await.map_err(|failure| {
            // Hoisted out of the macro: `tracing`'s `log` feature is on
            // across this workspace, so a call inside an event field
            // compiles twice and llvm-cov reports the dead copy.
            let cause = failure.without_url().to_string();
            let url = self.url.clone();
            let error_code = error_code::AUTH_UNAVAILABLE.as_str();
            tracing::warn!(url, cause, error_code, event = "jwks_fetch_failed");
            VerifyError::KeySetUnavailable
        })?;
        let status = response.status();
        if !status.is_success() {
            let code = status.as_u16();
            let url = self.url.clone();
            let error_code = error_code::AUTH_UNAVAILABLE.as_str();
            tracing::warn!(url, code, error_code, event = "jwks_fetch_rejected");
            return Err(VerifyError::KeySetUnavailable);
        }
        read_capped(response, JWKS_MAX_RESPONSE_BYTES, INITIAL_BODY_BYTES)
            .await
            .map_err(|broke| {
                let url = self.url.clone();
                let error_code = error_code::AUTH_UNAVAILABLE.as_str();
                match broke {
                    CapBreak::TooLarge => {
                        let cap = JWKS_MAX_RESPONSE_BYTES;
                        tracing::warn!(url, cap, error_code, event = "jwks_response_too_large");
                    }
                    CapBreak::Transport => {
                        tracing::warn!(url, error_code, event = "jwks_fetch_failed");
                    }
                }
                VerifyError::KeySetUnavailable
            })
    }
}
