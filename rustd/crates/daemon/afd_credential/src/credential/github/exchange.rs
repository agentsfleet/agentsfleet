//! Authenticated GitHub App exchange sized to run mode (`Full` vs `ReadOnly`).
//!
//! Two calls per mint, both under the App's signature: read the installation's
//! authorized permissions, then mint the installation token and verify the
//! returned permissions against both the installation and run mode.

use std::time::Duration;

use jiff::Timestamp;
use serde_json::Value;
use url::Url;

use super::api::{AppApi, Failure, sign};
use super::{GithubAccess, Granted, Installed, Permission, TokenRequest, WORKFLOWS, installation};
use crate::credential::outcome::{Minted, Outcome, Retry};
use crate::credential::platform::GithubApp;

/// Where an App reads one of its installations; the token is minted beneath it.
const INSTALLATIONS_ROUTE: &str = "/app/installations";

/// How long an installation token lasts, per GitHub's documentation.
// limit: AU07
pub const INSTALLATION_TOKEN_TTL: Duration = Duration::from_hours(1);

/// Everything one GitHub mint needs.
#[derive(Debug, Clone, Copy)]
pub struct Exchange<'a> {
    /// This deployment's App — the signing key never leaves the process.
    pub app: &'a GithubApp,
    /// The workspace's stored handle, naming which installation to mint for.
    pub handle: &'a Value,
    /// Run-mode permission ceiling (`Full` or `ReadOnly`).
    pub access: GithubAccess,
    /// Shared HTTP client for both App API calls.
    pub http: &'a reqwest::Client,
    /// Instant the App JWT is signed at and token expiry is measured from.
    pub now: Timestamp,
    /// Local ceiling on the minted token's lifetime; see [`INSTALLATION_TOKEN_TTL`].
    pub token_ttl: Duration,
}

/// Where GitHub's REST API lives; [`mint_at`] takes it so tests can point at a
/// loopback GitHub.
const GITHUB_API: &str = "https://api.github.com";

/// Mints a GitHub App installation token for the workspace installation.
pub async fn mint(exchange: Exchange<'_>) -> Outcome {
    mint_at(exchange, GITHUB_API).await
}

/// [`mint`] against the GitHub API rooted at `base`.
pub(super) async fn mint_at(exchange: Exchange<'_>, base: &str) -> Outcome {
    let Some(installation_id) = installation(exchange.handle) else {
        return Outcome::ReconnectRequired;
    };

    let Some(api) = Url::parse(base).ok().and_then(|base| {
        let key = jsonwebtoken::EncodingKey::from_rsa_pem(exchange.app.private_key_pem.as_bytes())
            .ok()?;
        let bearer = sign(exchange.app.app_id, &key, exchange.now)?;
        Some(AppApi::new(exchange.http, base, bearer))
    }) else {
        return Outcome::MintFailed(Retry::Permanent);
    };

    request_token(
        &api,
        installation_id,
        exchange.access,
        exchange.now,
        exchange.token_ttl,
    )
    .await
}

/// Reads the installation, posts the token request, and verifies the granted
/// permissions against `installed` and `access`.
pub(super) async fn request_token(
    api: &AppApi<'_>,
    installation_id: u64,
    access: GithubAccess,
    now: Timestamp,
    token_ttl: Duration,
) -> Outcome {
    let (granted, installed, request) = match mint_token(api, installation_id, access).await {
        Ok(answered) => answered,
        Err(failure) => return failure.into(),
    };

    if let Err(overreach) = granted.verify(access, &installed) {
        log_overreach(overreach, access, granted.permissions.len(), &request);
        return Outcome::MintFailed(Retry::Permanent);
    }

    if granted.token.is_empty() {
        return Outcome::MintFailed(Retry::Permanent);
    }
    let fallback_expiry = af_core::clock::after(now, token_ttl);
    let expires_at = granted
        .expires_at
        .as_deref()
        .and_then(|raw| raw.parse::<Timestamp>().ok())
        .map_or(fallback_expiry, |stated| stated.min(fallback_expiry));

    let edits_workflows = granted.permissions.get(WORKFLOWS) == Some(&Permission::Write);
    Outcome::Ok(Minted {
        token: granted.token,
        expires_at,
        rotated_refresh_token: None,
        edits_workflows,
    })
}

fn log_overreach(
    overreach: super::Overreach,
    access: GithubAccess,
    granted_count: usize,
    request: &TokenRequest,
) {
    let error_code = af_core::error_code::GH_MINT_FAILED.as_str();
    let event = &"github_mint_overreach";
    let message = format_args!(
        "discarding a GitHub token whose permissions exceed the installation or run mode"
    );
    if let Some(requested_count) = request.permissions().map(std::collections::BTreeMap::len) {
        tracing::warn!(
            message,
            error_code,
            ?overreach,
            ?access,
            granted_count,
            requested_count,
            event
        );
    } else {
        tracing::warn!(
            message,
            error_code,
            ?overreach,
            ?access,
            granted_count,
            event
        );
    }
}

async fn mint_token(
    api: &AppApi<'_>,
    installation_id: u64,
    access: GithubAccess,
) -> Result<(Granted, Installed, TokenRequest), Failure> {
    let installation = format!("{INSTALLATIONS_ROUTE}/{installation_id}");
    let installed: Installed = api.get(&installation).await?;
    let request = TokenRequest::for_access(access, &installed);
    let granted = api
        .post(&format!("{installation}/access_tokens"), &request)
        .await?;
    Ok((granted, installed, request))
}
