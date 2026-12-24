//! Hosted MCP OAuth uses the connector callback, one-time state and workspace vault.
use af_crypto::{mac::HmacSha256Tag, secret::SecretString};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use jiff::Timestamp;
use serde_json::{Map, Value};
use url::Url;

use crate::{exchange::AppCredentials, grant::parse::Grant, provider::Provider};

impl Provider {
    /// Canonical audience and destination of a hosted MCP credential.
    #[must_use]
    pub const fn mcp_resource(self) -> Option<&'static str> {
        match self.hosted() {
            Some(app) => Some(app.resource.as_str()),
            None => None,
        }
    }
}

// Recreate the private PKCE verifier on any replica from the spent round-trip nonce.
pub(crate) fn verifier(app: &AppCredentials, nonce: &str) -> SecretString {
    let tag =
        HmacSha256Tag::compute_peppered(&app.client_secret, &[b"mcp-pkce:v1:", nonce.as_bytes()]);
    SecretString::new(URL_SAFE_NO_PAD.encode(tag.as_bytes()))
}

pub(crate) fn authorize(
    provider: Provider,
    url: String,
    app: &AppCredentials,
    nonce: &str,
) -> Option<String> {
    let Some(server) = provider.hosted() else {
        return Some(url);
    };
    let mut url = Url::parse(&url).ok()?;
    let challenge = URL_SAFE_NO_PAD.encode(af_crypto::digest::sha256(
        verifier(app, nonce).expose().as_bytes(),
    ));
    if server.send_resource {
        url.query_pairs_mut()
            .append_pair("resource", &server.resource);
    }
    url.query_pairs_mut()
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", &challenge);
    Some(url.into())
}

pub(crate) fn grant(provider: Provider, response: &Value, now: Timestamp) -> Option<Grant> {
    if !response
        .get("token_type")?
        .as_str()?
        .eq_ignore_ascii_case("bearer")
    {
        return None;
    }
    let access = response.get("access_token")?.as_str()?.trim();
    if access.is_empty() {
        return None;
    }
    let mut handle = Map::new();
    handle.insert("access_token".into(), access.into());
    handle.insert("connected_at_ms".into(), now.as_millisecond().into());
    if let Some(refresh) = response
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        handle.insert("refresh_token".into(), refresh.into());
    }
    if let Some(expiry) = response.get("expires_in") {
        let ttl = expiry.as_i64().filter(|seconds| *seconds >= 0)?;
        handle.insert(
            "expires_at_ms".into(),
            now.as_millisecond()
                .checked_add(ttl.checked_mul(1000)?)?
                .into(),
        );
    }
    let _resource = provider.mcp_resource()?;
    Some(Grant {
        handle,
        external_person_id: None,
        install: None,
    })
}

/// Holds a server to where its credential may be sent. `app` is the published
/// app `name` belongs to, if any. A native connector's grant signs in to no
/// MCP server.
pub(super) fn check_destination(
    app: Option<Provider>,
    name: &str,
    endpoint: &str,
    kind: super::AuthKind,
) -> crate::error::Result<()> {
    if name == afd_vault::CHECKPOINT_KEY_NAME || Provider::parse(name).is_some() {
        return Err(crate::error::raise::mcp_secret_not_found());
    }
    if app
        .and_then(Provider::mcp_resource)
        .is_some_and(|resource| resource != endpoint || kind != super::AuthKind::BearerSecret)
    {
        return Err(crate::error::raise::mcp_invalid_input(
            "This OAuth credential belongs to a different resource",
        ));
    }
    Ok(())
}

pub(super) fn managed_error() -> crate::Error {
    crate::error::raise::mcp_invalid_input("Disconnect this provider in Apps & tools")
}

#[cfg(test)]
#[path = "hosted_tests.rs"]
mod tests;
