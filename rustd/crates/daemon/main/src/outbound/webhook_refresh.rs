//! Provider-agnostic periodic renewal of expiring dynamic webhooks.
//!
//! Sweeps once every 24 hours (with an initial 24-hour wait so idle windows
//! stay quiet) over every connector whose [`afd_connector::registry::EventIngress`]
//! declares `refresh_after_secs`, delegating each renewal to [`afd_connector::WebhookRegistrar`].

use std::time::Duration;

use afd_connector::{Grants, Provider, refresh_registrar};
use afd_outbound::{TokenLookup, TokenSource};
use jiff::{SignedDuration, Timestamp};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Supervised background task name for dynamic webhook TTL renewal.
pub(super) const WEBHOOK_REFRESH_WORKER: &str = "connector:webhook_refresh";

/// Daily sweep cadence; keeps idle Postgres traffic at zero while renewing
/// expiring dynamic webhooks well ahead of vendor expiration.
const SWEEP_INTERVAL: Duration = Duration::from_hours(24);

/// Runs a single refresh pass across every connector with finite-TTL webhooks
/// and returns the total number of webhooks successfully extended.
pub(super) async fn refresh_due_webhooks<T: TokenSource>(
    grants: &Grants,
    tokens: &T,
    client: &reqwest::Client,
    pinned: Option<&str>,
    now: Timestamp,
) -> usize {
    let mut total = 0_usize;
    for &provider in Provider::ALL {
        let Some(age_secs) = provider
            .event_ingress()
            .and_then(|ingress| ingress.refresh_after_secs)
        else {
            continue;
        };
        total = total.saturating_add(
            refresh_provider_webhooks(grants, tokens, client, pinned, provider, now, age_secs)
                .await,
        );
    }
    total
}

async fn refresh_provider_webhooks<T: TokenSource>(
    grants: &Grants,
    tokens: &T,
    client: &reqwest::Client,
    pinned: Option<&str>,
    provider: Provider,
    now: Timestamp,
    age_secs: i64,
) -> usize {
    let cutoff = now - SignedDuration::from_secs(age_secs);
    let stale = match grants.stale_webhooks(provider, cutoff).await {
        Ok(rows) => rows,
        Err(fault) => {
            let code = fault.code();
            let id = provider.id();
            tracing::warn!(provider = id, error_code = %code, event = "connector_webhook_refresh_list_failed");
            return 0;
        }
    };
    let mut refreshed = 0_usize;
    for row in stale {
        if let TokenLookup::Ready(auth) = tokens.resolve(&row.workspace_id, provider, None).await
            && let Some(registrar) =
                refresh_registrar(provider, row.external_account_id.clone(), auth.token)
            && registrar.refresh(client, pinned, &row.webhook_id).await
            && grants
                .set_install_webhook_id(
                    &row.workspace_id,
                    provider,
                    &row.external_account_id,
                    &row.webhook_id,
                )
                .await
                .is_ok()
        {
            refreshed = refreshed.saturating_add(1);
        }
    }
    if refreshed > 0 {
        let id = provider.id();
        tracing::info!(
            provider = id,
            refreshed,
            event = "connector_webhooks_refreshed"
        );
    }
    refreshed
}

/// Runs the daily dynamic-webhook refresh loop until `shutdown` is cancelled.
pub(super) async fn run_refresh_loop<T: TokenSource>(
    grants: Grants,
    tokens: T,
    client: reqwest::Client,
    shutdown: CancellationToken,
) {
    run_refresh_loop_with(SWEEP_INTERVAL, grants, tokens, client, shutdown).await;
}

pub(super) async fn run_refresh_loop_with<T: TokenSource>(
    interval: Duration,
    grants: Grants,
    tokens: T,
    client: reqwest::Client,
    shutdown: CancellationToken,
) {
    let mut tick = tokio::time::interval_at(Instant::now() + interval, interval);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = tick.tick() => {
                let _ = refresh_due_webhooks(&grants, &tokens, &client, None, af_core::clock::now()).await;
            }
        }
    }
}
