//! Composable, trait-based inbound webhook verification mechanisms.
//!
//! Each verification mechanism (`PlatformHmacVerifier`, `BearerHs256JwtVerifier`,
//! `RegionalJwksJwtVerifier`) implements [`InboundWebhookVerifier`] without a
//! provider-named auth enum, so future connectors compose existing mechanisms.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;

use af_webhook::Scheme;
use afd_connector::Provider;
use axum::body::Bytes;
use http::HeaderMap;

use super::verify_platform::{ProvenEvent, verified_connector_events};
use crate::handler::Refusal;
use crate::services::IngressPlane;

#[path = "verifier_jwt.rs"]
mod jwt;

pub(crate) use self::jwt::{BearerHs256JwtVerifier, RegionalJwksJwtVerifier};

/// Boxed future returned by [`InboundWebhookVerifier::verify`].
pub(crate) type VerifyFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Unverified inbound delivery handed to an [`InboundWebhookVerifier`].
pub(crate) struct InboundRequest<'a> {
    pub(crate) provider: Provider,
    pub(crate) account_hint: Option<&'a str>,
    pub(crate) headers: &'a HeaderMap,
    pub(crate) body: Bytes,
}

/// Cryptographically authenticates an inbound provider webhook before any JSON
/// routing inspects its payload.
pub(crate) trait InboundWebhookVerifier<D: IngressPlane>: fmt::Debug + Send + Sync {
    fn verify<'a>(
        &'a self,
        services: &'a Arc<D>,
        request: InboundRequest<'a>,
    ) -> VerifyFuture<'a, Result<ProvenEvent, Refusal>>;
}

/// Resolves the composable verifier for an `EventProducer::AppEvent` connector.
pub(crate) fn app_event_verifier<D: IngressPlane>(
    provider: Provider,
    scheme: Scheme,
) -> Box<dyn InboundWebhookVerifier<D>> {
    match provider {
        Provider::Jira => Box::new(BearerHs256JwtVerifier::new(Some(scheme))),
        Provider::Zoho => Box::new(RegionalJwksJwtVerifier::zoho_desk()),
        Provider::Slack
        | Provider::GitHub
        | Provider::Linear
        | Provider::NotionMcp
        | Provider::SentryMcp
        | Provider::Pushover => Box::new(PlatformHmacVerifier::new(scheme)),
    }
}

/// Verifies deliveries signed with a deployment-level `<provider>-app` HMAC secret.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlatformHmacVerifier {
    scheme: Scheme,
}

impl PlatformHmacVerifier {
    pub(crate) const fn new(scheme: Scheme) -> Self {
        Self { scheme }
    }
}

impl<D: IngressPlane> InboundWebhookVerifier<D> for PlatformHmacVerifier {
    fn verify<'a>(
        &'a self,
        services: &'a Arc<D>,
        request: InboundRequest<'a>,
    ) -> VerifyFuture<'a, Result<ProvenEvent, Refusal>> {
        let scheme = self.scheme;
        Box::pin(async move {
            let proof = verified_connector_events(
                services,
                request.provider,
                scheme,
                request.headers,
                request.body,
            )
            .await?;
            Ok(ProvenEvent::platform(proof.body))
        })
    }
}

#[cfg(test)]
#[path = "verifier_tests.rs"]
mod tests;
