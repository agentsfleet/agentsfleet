//! JWT-backed [`InboundWebhookVerifier`] implementations:
//! - [`BearerHs256JwtVerifier`]: OAuth 2.0 `Authorization: Bearer <HS256 JWT>`
//!   signed with `<provider>-app.client_secret` (Jira Cloud), with optional
//!   manual per-workspace HMAC fallback when `Authorization` is absent.
//! - [`RegionalJwksJwtVerifier`]: RS256 JWT verified via cached regional JWKS
//!   (Zoho Desk `X-ZDesk-JWT` with `iss`, `aud`, and millisecond/second `exp`).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use af_core::clock::after;
use af_core::error_code;
use af_webhook::{MAX_DRIFT_SECONDS, Refusal as WallRefusal, Scheme};
use afd_connector::{Provider, zoho};
use axum::body::Bytes;
use http::header::AUTHORIZATION;
use jiff::Timestamp;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;

use super::{InboundRequest, InboundWebhookVerifier, VerifyFuture};
use crate::handler::Refusal;
use crate::handler::webhook::text;
use crate::handler::webhook::verify::wall;
use crate::handler::webhook::verify_platform::{EVENT_PLATFORM, ProvenEvent, checked};
use crate::services::{IngressPlane, WebhookDelivery as _, WorkspaceConnectors as _};

/// Upper bound on how far in the future a provider JWT `iat` claim may sit,
/// matching [`af_webhook::MAX_DRIFT_SECONDS`] (5 minutes).
const JWT_MAX_FUTURE_IAT: Duration = Duration::from_secs(MAX_DRIFT_SECONDS.unsigned_abs());
/// Boundary separating Unix seconds (`~1.8e9`) from Unix milliseconds (`~1.8e12`).
const UNIX_MILLIS_THRESHOLD: u64 = 10_000_000_000;

const DETAIL_JWKS_UNAVAILABLE: &str = "Webhook verification keys are temporarily unavailable.";

/// Verifies OAuth 2.0 `Authorization: Bearer <HS256 JWT>` webhooks signed with
/// `<provider>-app`'s `client_secret`, with optional manual HMAC fallback.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BearerHs256JwtVerifier {
    fallback_hmac: Option<Scheme>,
}

impl BearerHs256JwtVerifier {
    pub(crate) const fn new(fallback_hmac: Option<Scheme>) -> Self {
        Self { fallback_hmac }
    }
}

#[derive(Debug, Deserialize)]
struct Hs256Claims {
    exp: Option<i64>,
    nbf: Option<i64>,
    iat: Option<i64>,
}

impl<D: IngressPlane> InboundWebhookVerifier<D> for BearerHs256JwtVerifier {
    fn verify<'a>(
        &'a self,
        services: &'a Arc<D>,
        request: InboundRequest<'a>,
    ) -> VerifyFuture<'a, Result<ProvenEvent, Refusal>> {
        let fallback_hmac = self.fallback_hmac;
        Box::pin(async move {
            if request.headers.contains_key(AUTHORIZATION) {
                let auth_header = text(request.headers, AUTHORIZATION.as_str())
                    .ok_or_else(|| wall(WallRefusal::Signature))?;
                return verify_bearer_hs256(services, request.provider, auth_header, request.body)
                    .await;
            }
            let scheme = fallback_hmac.ok_or_else(|| wall(WallRefusal::Signature))?;
            verify_workspace_hmac(services, scheme, request).await
        })
    }
}

async fn verify_bearer_hs256<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    auth_header: &str,
    body: Bytes,
) -> Result<ProvenEvent, Refusal> {
    let token = strip_bearer_prefix(auth_header).ok_or_else(|| wall(WallRefusal::Signature))?;
    let admin = services
        .platform_admin_workspace()
        .ok_or_else(|| wall(WallRefusal::Unconfigured))?;
    let secret = services
        .connectors()
        .app_client_secret(admin, provider)
        .await
        .map_err(Refusal::at(EVENT_PLATFORM))?
        .ok_or_else(|| wall(WallRefusal::Unconfigured))?;
    validate_hs256_jwt(token, secret.expose(), services.now())?;
    Ok(ProvenEvent::platform(body))
}

pub(super) fn strip_bearer_prefix(header: &str) -> Option<&str> {
    let (scheme, token) = header.split_once(' ')?;
    let trimmed = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !trimmed.is_empty()).then_some(trimmed)
}

fn jwt_validation(alg: Algorithm) -> Validation {
    let mut validation = Validation::new(alg);
    validation.validate_exp = false;
    validation.validate_nbf = false;
    validation.validate_aud = false;
    validation.required_spec_claims.clear();
    validation
}

pub(super) fn validate_hs256_jwt(
    token: &str,
    secret: &[u8],
    now: Timestamp,
) -> Result<(), Refusal> {
    let header = decode_header(token).map_err(|_jwt| wall(WallRefusal::Signature))?;
    if header.alg != Algorithm::HS256 {
        return Err(wall(WallRefusal::Signature));
    }
    let key = DecodingKey::from_secret(secret).map_err(|_key| wall(WallRefusal::Unconfigured))?;
    let decoded = decode::<Hs256Claims>(token, &key, &jwt_validation(Algorithm::HS256))
        .map_err(|_jwt| wall(WallRefusal::Signature))?;
    let c = decoded.claims;
    validate_time_claims(c.exp, c.nbf, c.iat, now)
}

async fn verify_workspace_hmac<D: IngressPlane>(
    services: &Arc<D>,
    scheme: Scheme,
    request: InboundRequest<'_>,
) -> Result<ProvenEvent, Refusal> {
    // Reject unsigned requests before spending any DB or vault round trip.
    if request.headers.get(scheme.signature_header()).is_none() {
        return Err(wall(WallRefusal::Signature));
    }
    let account_id = request
        .account_hint
        .ok_or_else(|| wall(WallRefusal::Signature))?;
    let workspace = services
        .ingress()
        .installation_workspace(request.provider.id(), account_id)
        .await
        .map_err(Refusal::at(EVENT_PLATFORM))?
        .ok_or_else(|| wall(WallRefusal::Signature))?;
    let secret = services
        .connectors()
        .workspace_webhook_secret(&workspace, request.provider)
        .await
        .map_err(Refusal::at(EVENT_PLATFORM))?
        .ok_or_else(|| wall(WallRefusal::Signature))?;
    let proof = checked(
        services,
        scheme,
        &secret,
        scheme.signature_header(),
        scheme.timestamp_header(),
        request.headers,
        request.body,
    )?;
    Ok(ProvenEvent::workspace(proof.body, workspace))
}

/// Verifies RS256 JWT webhooks against a provider's cached regional JWKS endpoint.
#[derive(Clone, Copy)]
pub(crate) struct RegionalJwksJwtVerifier {
    jwt_header: &'static str,
    issuer_prefix: &'static str,
    audience_prefix: &'static str,
    jwks_resolver: fn(Option<&str>) -> String,
}

impl fmt::Debug for RegionalJwksJwtVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegionalJwksJwtVerifier")
            .field("jwt_header", &self.jwt_header)
            .field("issuer_prefix", &self.issuer_prefix)
            .field("audience_prefix", &self.audience_prefix)
            .finish_non_exhaustive()
    }
}

impl RegionalJwksJwtVerifier {
    pub(crate) const fn new(
        jwt_header: &'static str,
        issuer_prefix: &'static str,
        audience_prefix: &'static str,
        jwks_resolver: fn(Option<&str>) -> String,
    ) -> Self {
        Self {
            jwt_header,
            issuer_prefix,
            audience_prefix,
            jwks_resolver,
        }
    }

    pub(crate) const fn zoho_desk() -> Self {
        Self::new("x-zdesk-jwt", "orgId:", "webhookId:", zoho::jwks_url)
    }
}

#[derive(Debug, Deserialize)]
struct JwksClaims {
    iss: Option<String>,
    aud: Option<String>,
    exp: Option<i64>,
    nbf: Option<i64>,
    iat: Option<i64>,
}

impl<D: IngressPlane> InboundWebhookVerifier<D> for RegionalJwksJwtVerifier {
    fn verify<'a>(
        &'a self,
        services: &'a Arc<D>,
        request: InboundRequest<'a>,
    ) -> VerifyFuture<'a, Result<ProvenEvent, Refusal>> {
        let cfg = *self;
        Box::pin(async move { verify_regional_jwks(services, cfg, request).await })
    }
}

async fn verify_regional_jwks<D: IngressPlane>(
    services: &Arc<D>,
    cfg: RegionalJwksJwtVerifier,
    request: InboundRequest<'_>,
) -> Result<ProvenEvent, Refusal> {
    let token =
        text(request.headers, cfg.jwt_header).ok_or_else(|| wall(WallRefusal::Signature))?;
    let header = decode_header(token).map_err(|_jwt| wall(WallRefusal::Signature))?;
    let kid = header
        .kid
        .filter(|k| !k.is_empty())
        .ok_or_else(|| wall(WallRefusal::Signature))?;
    if header.alg != Algorithm::RS256 {
        return Err(wall(WallRefusal::Signature));
    }
    let account_id = request
        .account_hint
        .ok_or_else(|| wall(WallRefusal::Signature))?;
    let workspace = services
        .ingress()
        .installation_workspace(request.provider.id(), account_id)
        .await
        .map_err(Refusal::at(EVENT_PLATFORM))?
        .ok_or_else(|| wall(WallRefusal::Signature))?;
    let install = services
        .connectors()
        .install_webhook_context(&workspace, request.provider)
        .await
        .map_err(Refusal::at(EVENT_PLATFORM))?
        .ok_or_else(|| wall(WallRefusal::Signature))?;
    let webhook_id = install
        .webhook_id
        .as_deref()
        .ok_or_else(|| wall(WallRefusal::Signature))?;
    let jwks_url = (cfg.jwks_resolver)(install.api_domain.as_deref());
    let key = resolve_jwks_key(services, &jwks_url, &kid).await?;
    let expected_iss = format!("{}{}", cfg.issuer_prefix, install.external_account_id);
    let expected_aud = format!("{}{webhook_id}", cfg.audience_prefix);
    validate_rs256_claims(
        token,
        key.decoding_key(),
        &expected_iss,
        &expected_aud,
        services.now(),
    )?;
    Ok(ProvenEvent::workspace(request.body, workspace))
}

async fn fetch_jwks<D: IngressPlane>(
    services: &Arc<D>,
    jwks_url: &str,
    force_refresh: bool,
) -> Result<Arc<afd_identity::JwkKeySet>, Refusal> {
    services
        .connectors()
        .webhook_jwks(jwks_url, force_refresh)
        .await
        .map_err(|_err| Refusal::coded(error_code::AUTH_UNAVAILABLE, DETAIL_JWKS_UNAVAILABLE))
}

async fn resolve_jwks_key<D: IngressPlane>(
    services: &Arc<D>,
    jwks_url: &str,
    kid: &str,
) -> Result<afd_identity::SigningKey, Refusal> {
    if let Some(found) = fetch_jwks(services, jwks_url, false).await?.find(kid) {
        return Ok(found.clone());
    }
    fetch_jwks(services, jwks_url, true)
        .await?
        .find(kid)
        .cloned()
        .ok_or_else(|| wall(WallRefusal::Signature))
}

pub(super) fn validate_rs256_claims(
    token: &str,
    key: &DecodingKey,
    expected_iss: &str,
    expected_aud: &str,
    now: Timestamp,
) -> Result<(), Refusal> {
    let decoded = decode::<JwksClaims>(token, key, &jwt_validation(Algorithm::RS256))
        .map_err(|_jwt| wall(WallRefusal::Signature))?;
    let c = decoded.claims;
    if c.iss.as_deref() != Some(expected_iss) || c.aud.as_deref() != Some(expected_aud) {
        return Err(wall(WallRefusal::Signature));
    }
    validate_time_claims(c.exp, c.nbf, c.iat, now)
}

/// Enforces required `exp` (zero clock skew, matching `afd_identity`), optional
/// `nbf`, and bounded future `iat` using saturating clock arithmetic.
fn validate_time_claims(
    exp: Option<i64>,
    nbf: Option<i64>,
    iat: Option<i64>,
    now: Timestamp,
) -> Result<(), Refusal> {
    const JWT_MAX_FUTURE_EXP: Duration = Duration::from_secs(3_600);
    let exp_ts = exp
        .and_then(parse_unix_timestamp)
        .ok_or_else(|| wall(WallRefusal::StaleTimestamp))?;
    if now >= exp_ts || exp_ts > after(now, JWT_MAX_FUTURE_EXP) {
        return Err(wall(WallRefusal::StaleTimestamp));
    }
    if nbf.is_some_and(|raw| parse_unix_timestamp(raw).is_none_or(|ts| now < ts)) {
        return Err(wall(WallRefusal::StaleTimestamp));
    }
    if iat.is_some_and(|raw| {
        parse_unix_timestamp(raw).is_none_or(|ts| ts > after(now, JWT_MAX_FUTURE_IAT))
    }) {
        return Err(wall(WallRefusal::StaleTimestamp));
    }
    Ok(())
}

/// Parses a Unix timestamp expressed in either seconds or milliseconds without
/// overflowing on extreme negative values (`i64::MIN`).
pub(super) fn parse_unix_timestamp(value: i64) -> Option<Timestamp> {
    if value.unsigned_abs() >= UNIX_MILLIS_THRESHOLD {
        Timestamp::from_millisecond(value).ok()
    } else {
        Timestamp::from_second(value).ok()
    }
}
