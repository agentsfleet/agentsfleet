//! Unified `EventProducer::AppEvent` inbound verification and subscriber fan-out.

mod parse;
#[cfg(test)]
mod parse_tests;
mod zoho;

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
use tracing::Instrument as _;

use self::parse::{InboundEvent, ParsedInbound, account_hint, parse_many};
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
    query_account_id: Option<&str>,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<Response, Refusal> {
    let hint = account_hint(provider, query_account_id, headers, &body);
    let provider_id = provider.id();
    let proven = webhook::verified_app_event_delivery(
        services,
        provider,
        scheme,
        hint.as_deref(),
        headers,
        body,
    )
    .instrument(tracing::info_span!(
        "connector.webhook.verify",
        provider = provider_id
    ))
    .await?;
    let Ok(envelope) = serde_json::from_slice::<Value>(&proven.body) else {
        return Ok(dropped(provider, &proven.body, REASON_UNREADABLE));
    };
    dispatch_batch(services, provider, &envelope, &proven, hint.as_deref()).await
}

async fn dispatch_batch<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    envelope: &Value,
    proven: &webhook::verify_platform::ProvenEvent,
    hint: Option<&str>,
) -> Result<Response, Refusal> {
    let provider_id = provider.id();
    let mut first_accepted: Option<Accepted<'static>> = None;
    let mut last_drop: Option<&'static str> = None;
    let mut dropped_items = 0_usize;
    for parsed in parse_many(provider, envelope, &proven.body, hint) {
        match dispatch_one(services, provider, parsed, proven).await? {
            ItemOutcome::Accepted(accepted) => {
                if first_accepted.is_none() {
                    first_accepted = Some(accepted);
                }
            }
            ItemOutcome::Dropped(reason) => {
                dropped_items = dropped_items.saturating_add(1);
                if reason != REASON_SELF_LOOP {
                    tracing::debug!(
                        provider = provider_id,
                        reason,
                        event = "connector_batch_item_dropped"
                    );
                }
                last_drop = Some(reason);
            }
        }
    }
    if let Some(accepted) = first_accepted {
        if dropped_items > 0 {
            let last_reason = last_drop.unwrap_or(REASON_UNREADABLE);
            tracing::info!(
                provider = provider_id,
                dropped_items,
                last_reason,
                event = "connector_batch_partial_drop"
            );
        }
        return Ok((StatusCode::OK, Json(EventsAnswer::Accepted(accepted))).into_response());
    }
    Ok(dropped(
        provider,
        &proven.body,
        last_drop.unwrap_or(REASON_UNREADABLE),
    ))
}

enum ItemOutcome {
    Accepted(Accepted<'static>),
    Dropped(&'static str),
}

async fn dispatch_one<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    parsed: ParsedInbound,
    proven: &webhook::verify_platform::ProvenEvent,
) -> Result<ItemOutcome, Refusal> {
    let event = match parsed {
        ParsedInbound::Accept(event) => event,
        ParsedInbound::SelfLoop { account_id } => {
            let label = resolve_workspace(services, provider, &account_id, proven)
                .await?
                .map_or(account_id, |id| id.as_str().to_owned());
            log_self_loop(provider.id(), &label);
            return Ok(ItemOutcome::Dropped(REASON_SELF_LOOP));
        }
        ParsedInbound::Drop(reason) => return Ok(ItemOutcome::Dropped(reason)),
    };
    let Some(workspace) = resolve_workspace(services, provider, &event.account_id, proven).await?
    else {
        return Ok(ItemOutcome::Dropped(REASON_ACCOUNT_NOT_MAPPED));
    };
    let fleets = match services
        .ingress()
        .provider_subscribers(&workspace, provider.id(), &event.event_name)
        .await
        .map_err(Refusal::at(EVENT_APPEND))?
    {
        Fanout::To(fleets) => fleets,
        Fanout::Nobody => Vec::new(),
    };
    let Some((first, rest)) = fleets.split_first() else {
        return Ok(ItemOutcome::Dropped(
            error_code::WEBHOOK_SUBSCRIPTION_NOT_FOUND.as_str(),
        ));
    };
    deliver_to_fleets(services, provider, first, rest, &event)
        .await
        .map(ItemOutcome::Accepted)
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
    first: &afd_ingress::Binding,
    rest: &[afd_ingress::Binding],
    event: &InboundEvent,
) -> Result<Accepted<'static>, Refusal> {
    let delivery = Delivery {
        event_id: &event.event_id,
        actor: &event.actor,
        request_json: &event.digest_json,
    };
    let reply = Some((provider.id(), event.reply_address.as_str()));
    let head = services
        .ingress()
        .deliver_with_reply(Surface::App, first, &delivery, reply)
        .await
        .map_err(Refusal::at(EVENT_APPEND))?;
    for binding in rest {
        let _admitted = services
            .ingress()
            .deliver_with_reply(Surface::App, binding, &delivery, reply)
            .await
            .map_err(Refusal::at(EVENT_APPEND))?;
    }
    Ok(Accepted {
        turn_id: Cow::Owned(head.stored.id.into()),
        replayed: head.replayed,
    })
}
