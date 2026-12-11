//! Unified `EventProducer::AppEvent` inbound verification and subscriber fan-out (`M269_002` §1).

mod parse;
#[cfg(test)]
mod parse_tests;

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_webhook::Scheme;
use afd_api_wire::ingress::{Accepted, EventsAnswer};
use afd_connector::Provider;
use afd_ingress::{Delivery, Fanout, Surface};
use axum::Json;
use axum::body::Bytes;
use axum::response::{IntoResponse as _, Response};
use http::{HeaderMap, StatusCode};
use serde_json::Value;

use self::parse::{InboundEvent, ParsedInbound, account_hint, parse};
use super::{REASON_UNREADABLE, dropped};
use crate::handler::{Refusal, webhook};
use crate::services::{IngressPlane, WebhookDelivery as _};

pub(crate) use self::parse::{REASON_SELF_LOOP, contains_self_marker};

const EVENT_APPEND: &str = "connector_app_event_append_failed";
const EVENT_SELF_LOOP: &str = "connector_self_loop_dropped";
const REASON_ACCOUNT_NOT_MAPPED: &str = "account_not_mapped";

/// Logs a dropped self-authored comment without logging payload text.
pub(crate) fn log_self_loop(provider: &str, workspace_id: &str) {
    let event = EVENT_SELF_LOOP;
    tracing::info!(provider, workspace_id, event);
}

/// Verifies and fans out an `EventProducer::AppEvent` delivery.
///
/// # Errors
/// Returns webhook verification refusals (401/503) or datastore failures.
pub(crate) async fn receive<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    scheme: Scheme,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<Response, Refusal> {
    let hint = account_hint(provider, headers, &body);
    let proven = webhook::verified_app_event_delivery(
        services,
        provider,
        scheme,
        hint.as_deref(),
        headers,
        body,
    )
    .await?;
    let Ok(envelope) = serde_json::from_slice::<Value>(&proven.body) else {
        return Ok(dropped(provider, &proven.body, REASON_UNREADABLE));
    };
    let event = match parse(provider, &envelope, &proven.body) {
        ParsedInbound::Accept(event) => event,
        ParsedInbound::SelfLoop { account_id } => {
            let label = resolve_workspace(services, provider, &account_id, &proven)
                .await?
                .map_or(account_id, |id| id.as_str().to_owned());
            log_self_loop(provider.id(), &label);
            return Ok(dropped(provider, &proven.body, REASON_SELF_LOOP));
        }
        ParsedInbound::Drop(reason) => return Ok(dropped(provider, &proven.body, reason)),
    };
    let Some(workspace) = resolve_workspace(services, provider, &event.account_id, &proven).await?
    else {
        return Ok(dropped(provider, &proven.body, REASON_ACCOUNT_NOT_MAPPED));
    };
    let Fanout::To(fleets) = services
        .ingress()
        .provider_subscribers(&workspace, provider.id(), &event.event_name)
        .await
        .map_err(Refusal::at(EVENT_APPEND))?
    else {
        return Ok(dropped(
            provider,
            &proven.body,
            error_code::WEBHOOK_SUBSCRIPTION_NOT_FOUND.as_str(),
        ));
    };
    deliver_to_fleets(services, provider, &fleets, &event).await
}

async fn resolve_workspace<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    account_id: &str,
    proof: &webhook::verify_platform::ProvenEvent,
) -> Result<Option<Uuid7>, Refusal> {
    let workspace = services
        .ingress()
        .installation_workspace(provider.id(), account_id)
        .await
        .map_err(Refusal::at(EVENT_APPEND))?;
    proof.authorize(workspace)
}

async fn deliver_to_fleets<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    fleets: &[afd_ingress::Binding],
    event: &InboundEvent,
) -> Result<Response, Refusal> {
    let mut first_turn: Option<(Uuid7, bool)> = None;
    for binding in fleets {
        let admitted = services
            .ingress()
            .deliver_with_reply(
                Surface::App,
                binding,
                &Delivery {
                    event_id: &event.event_id,
                    actor: &event.actor,
                    request_json: &event.digest_json,
                },
                Some((provider.id(), &event.reply_address)),
            )
            .await
            .map_err(Refusal::at(EVENT_APPEND))?;
        if first_turn.is_none() {
            first_turn = Some((admitted.stored.id, admitted.replayed));
        }
    }
    let Some((turn_id, replayed)) = first_turn else {
        return Ok(dropped(
            provider,
            &Bytes::new(),
            error_code::WEBHOOK_SUBSCRIPTION_NOT_FOUND.as_str(),
        ));
    };
    Ok((
        StatusCode::OK,
        Json(EventsAnswer::Accepted(Accepted {
            turn_id: Cow::Owned(turn_id.into()),
            replayed,
        })),
    )
        .into_response())
}
