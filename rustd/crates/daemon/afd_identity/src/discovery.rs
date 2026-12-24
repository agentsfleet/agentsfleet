//! Standard `OpenID` Connect discovery (`/.well-known/openid-configuration`) and
//! `/userinfo` profile resolution for self-hosted providers such as Rauthy.

use std::time::Duration;

use af_core::error_code;
use afd_auth::principal::Subject;
use afd_auth::verifier::{VerifiedProfile, VerifyError};

use crate::capped::{CapBreak, read_capped};
use crate::error::{ClaimUnavailable, Result};
use crate::provider::{JSON_MEDIA_TYPE, USER_MAX_RESPONSE_BYTES};

/// Well-known `OpenID` Connect discovery suffix appended to the issuer URL.
const DISCOVERY_SUFFIX: &str = "/.well-known/openid-configuration";

/// Maximum accepted bytes for a discovery document (`64 KiB`).
const DISCOVERY_MAX_BYTES: usize = 64 * 1024;

/// Initial buffer allocation for discovery and userinfo payloads (`4 KiB`).
const INITIAL_BODY_BYTES: usize = 4 * 1024;

/// Discovered `OpenID` Connect provider endpoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OidcDiscovery {
    /// Issuer URL published in the discovery document.
    pub issuer: Box<str>,
    /// Key-set endpoint (`jwks_uri`).
    pub jwks_uri: Box<str>,
    /// Optional `OpenID` Connect `UserInfo` endpoint (`userinfo_endpoint`).
    pub userinfo_endpoint: Option<Box<str>>,
}

#[derive(Debug, serde::Deserialize)]
struct DiscoveryDocument {
    issuer: Option<String>,
    jwks_uri: Option<String>,
    userinfo_endpoint: Option<String>,
}

/// Fetches `{issuer}/.well-known/openid-configuration` and validates its URLs.
///
/// # Errors
/// [`VerifyError::KeySetUnavailable`] when the discovery document cannot be
/// fetched, parsed, or carries no usable `jwks_uri`.
pub async fn discover(
    issuer: &str,
    timeout: Duration,
    transport: &crate::Transport,
) -> Result<OidcDiscovery, VerifyError> {
    let base = issuer.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err(VerifyError::KeySetUnavailable);
    }
    let url = format!("{base}{DISCOVERY_SUFFIX}");
    let client = transport
        .builder(timeout)
        .build()
        .map_err(|_unbuildable| VerifyError::KeySetUnavailable)?;
    let response = client
        .get(&url)
        .header(reqwest::header::ACCEPT, JSON_MEDIA_TYPE)
        .send()
        .await
        .map_err(|failure| {
            let cause = failure.without_url().to_string();
            let error_code = error_code::AUTH_UNAVAILABLE.as_str();
            tracing::warn!(url, cause, error_code, event = "oidc_discovery_failed");
            VerifyError::KeySetUnavailable
        })?;
    let status = response.status();
    if !status.is_success() {
        let code = status.as_u16();
        let error_code = error_code::AUTH_UNAVAILABLE.as_str();
        tracing::warn!(url, code, error_code, event = "oidc_discovery_rejected");
        return Err(VerifyError::KeySetUnavailable);
    }
    let body = read_capped(response, DISCOVERY_MAX_BYTES, INITIAL_BODY_BYTES)
        .await
        .map_err(|_broke| VerifyError::KeySetUnavailable)?;
    parse_discovery(&body, base)
}

fn parse_discovery(body: &[u8], expected_issuer: &str) -> Result<OidcDiscovery, VerifyError> {
    let doc: DiscoveryDocument = af_core::json::object_from_slice(body)
        .map_err(|_invalid| VerifyError::KeySetUnavailable)?;
    let issuer = doc
        .issuer
        .filter(|raw| {
            is_secret_safe_url(raw) && raw.trim().trim_end_matches('/') == expected_issuer
        })
        .ok_or(VerifyError::KeySetUnavailable)?;
    let jwks_uri = doc
        .jwks_uri
        .filter(|raw| is_same_origin_secret_url(raw, &issuer))
        .ok_or(VerifyError::KeySetUnavailable)?;
    let userinfo_endpoint = doc
        .userinfo_endpoint
        .filter(|raw| is_same_origin_secret_url(raw, &issuer))
        .map(Into::into);
    Ok(OidcDiscovery {
        issuer: issuer.into(),
        jwks_uri: jwks_uri.into(),
        userinfo_endpoint,
    })
}

fn is_same_origin_secret_url(raw: &str, issuer: &str) -> bool {
    if !is_secret_safe_url(raw) {
        return false;
    }
    let (Ok(endpoint), Ok(base)) = (reqwest::Url::parse(raw), reqwest::Url::parse(issuer)) else {
        return false;
    };
    endpoint.origin() == base.origin()
}

/// Only `https://` or plain `http://` on a loopback host (`localhost`,
/// `127.0.0.1`, `::1`), with no embedded credentials, may receive live bearer
/// tokens.
fn is_secret_safe_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    match url.scheme() {
        "https" => url.host_str().is_some(),
        "http" => matches!(
            url.host_str(),
            Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
        ),
        _ => false,
    }
}

/// Calls a provider's OIDC `/userinfo` endpoint with a caller's access token to
/// lift a verified email address for Just-In-Time self-hosted account bootstrap.
#[derive(Debug, Clone)]
pub struct UserInfoClient {
    client: reqwest::Client,
    endpoint: Box<str>,
}

#[derive(Debug, serde::Deserialize)]
struct UserInfoDocument {
    sub: Option<String>,
    email: Option<String>,
    email_verified: Option<bool>,
    name: Option<String>,
    preferred_username: Option<String>,
}

impl UserInfoClient {
    /// Builds a client pinned to the discovered `userinfo_endpoint`.
    ///
    /// # Errors
    /// [`ClaimUnavailable::Unreachable`] when the endpoint URL is unusable or
    /// the HTTP client fails to build.
    pub fn new(
        endpoint: impl Into<Box<str>>,
        timeout: Duration,
        transport: &crate::Transport,
    ) -> Result<Self, ClaimUnavailable> {
        let endpoint = endpoint.into();
        if !is_secret_safe_url(&endpoint) {
            return Err(ClaimUnavailable::Unreachable);
        }
        let client = transport
            .builder(timeout)
            .build()
            .map_err(|_unbuildable| ClaimUnavailable::Unreachable)?;
        Ok(Self { client, endpoint })
    }

    /// Reads `/userinfo` with `bearer` and returns a verified profile only when
    /// `sub` matches `expected_subject` and `email_verified` is `true`.
    ///
    /// # Errors
    /// [`ClaimUnavailable::Unreachable`] when the provider fails or answers with
    /// an unexpected status or oversized body.
    pub async fn fetch(
        &self,
        bearer: &str,
        expected_subject: &Subject,
    ) -> Result<Option<VerifiedProfile>, ClaimUnavailable> {
        let response = self
            .client
            .get(&*self.endpoint)
            .bearer_auth(bearer)
            .header(reqwest::header::ACCEPT, JSON_MEDIA_TYPE)
            .send()
            .await
            .map_err(|failure| {
                let cause = failure.without_url().to_string();
                let error_code = error_code::AUTH_UNAVAILABLE.as_str();
                tracing::warn!(cause, error_code, event = "oidc_userinfo_failed");
                ClaimUnavailable::Unreachable
            })?;
        let status = response.status().as_u16();
        if matches!(status, 400 | 401 | 403) {
            return Ok(None);
        }
        if !(200..=299).contains(&status) {
            let error_code = error_code::AUTH_UNAVAILABLE.as_str();
            tracing::warn!(status, error_code, event = "oidc_userinfo_rejected");
            return Err(ClaimUnavailable::Unreachable);
        }
        let body = read_capped(response, USER_MAX_RESPONSE_BYTES, INITIAL_BODY_BYTES)
            .await
            .map_err(|broke| {
                if broke == CapBreak::TooLarge {
                    let cap = USER_MAX_RESPONSE_BYTES;
                    let error_code = error_code::AUTH_UNAVAILABLE.as_str();
                    tracing::warn!(cap, error_code, event = "oidc_userinfo_too_large");
                }
                ClaimUnavailable::Unreachable
            })?;
        Ok(extract_userinfo(&body, expected_subject))
    }
}

fn extract_userinfo(body: &[u8], expected_subject: &Subject) -> Option<VerifiedProfile> {
    let doc: UserInfoDocument = af_core::json::object_from_slice(body).ok()?;
    if doc.sub.as_deref() != Some(expected_subject.as_str()) {
        return None;
    }
    if doc.email_verified != Some(true) {
        return None;
    }
    let email = doc
        .email
        .as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty() && raw.contains('@'))?;
    let display_name = doc
        .name
        .as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
        .or_else(|| {
            doc.preferred_username
                .as_deref()
                .map(str::trim)
                .filter(|raw| !raw.is_empty())
        })
        .map(Into::into);
    Some(VerifiedProfile {
        email: email.into(),
        display_name,
    })
}
