//! Provider-agnostic periodic renewal of expiring dynamic webhooks.
//!
//! Starts 5 minutes after boot (keeping startup idle windows at zero queries
//! while preventing daily deploys from starving renewal) and sweeps hourly
//! using atomic `FOR UPDATE SKIP LOCKED` lease claims so multi-replica rollouts
//! never race single-use OAuth refresh tokens.

use std::time::Duration;

use af_core::clock::{after, before};
use afd_connector::{Grants, Provider, StaleWebhook, refresher_for};
use afd_outbound::{TokenLookup, TokenSource};
use jiff::Timestamp;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Supervised background task name for dynamic webhook TTL renewal.
pub(super) const WEBHOOK_REFRESH_WORKER: &str = "connector:webhook_refresh";

/// Post-boot delay: sits past the idle-boot window while still running well
/// inside short deployment lifecycles so expiring webhooks never starve.
const SWEEP_INITIAL_DELAY: Duration = Duration::from_mins(5);

/// Hourly sweep interval; also serves as the claim lease window so a transient
/// vendor failure retries automatically an hour later instead of waiting 15 days.
const SWEEP_INTERVAL: Duration = Duration::from_hours(1);

/// Maximum stale webhook rows claimed per replica sweep.
const CLAIM_BATCH_LIMIT: i64 = 50;

/// Runs a single multi-replica-safe refresh pass across every connector with
/// finite-TTL webhooks, honouring `shutdown` between and during vendor calls.
pub(super) async fn refresh_due_webhooks<T: TokenSource>(
    grants: &Grants,
    tokens: &T,
    client: &reqwest::Client,
    pinned: Option<&str>,
    now: Timestamp,
    shutdown: &CancellationToken,
) -> usize {
    let mut total = 0_usize;
    for &provider in Provider::ALL {
        if shutdown.is_cancelled() {
            break;
        }
        let Some(age_secs) = provider
            .event_ingress()
            .and_then(|ingress| ingress.refresh_after_secs)
        else {
            continue;
        };
        let age = Duration::from_secs(age_secs.unsigned_abs());
        let pass =
            refresh_provider_webhooks(grants, tokens, client, pinned, provider, now, age, shutdown)
                .await;
        total = total.saturating_add(pass);
    }
    total
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal worker pass takes injected dependencies explicitly for unit tests"
)]
async fn refresh_provider_webhooks<T: TokenSource>(
    grants: &Grants,
    tokens: &T,
    client: &reqwest::Client,
    pinned: Option<&str>,
    provider: Provider,
    now: Timestamp,
    age: Duration,
    shutdown: &CancellationToken,
) -> usize {
    let cutoff = before(now, age);
    let lease_stamp = after(cutoff, SWEEP_INTERVAL);
    let id = provider.id();
    let stale = match grants
        .claim_stale_webhooks(provider, cutoff, lease_stamp, CLAIM_BATCH_LIMIT)
        .await
    {
        Ok(rows) => rows,
        Err(fault) => {
            let code = fault.code();
            tracing::warn!(provider = id, error_code = %code, event = "connector_webhook_refresh_claim_failed");
            return 0;
        }
    };
    let mut refreshed = 0_usize;
    for row in stale {
        if refresh_one_webhook(grants, tokens, client, pinned, provider, &row, shutdown).await {
            refreshed = refreshed.saturating_add(1);
        } else if shutdown.is_cancelled() {
            break;
        }
    }
    if refreshed > 0 {
        tracing::info!(
            provider = id,
            refreshed,
            event = "connector_webhooks_refreshed"
        );
    }
    refreshed
}

async fn refresh_one_webhook<T: TokenSource>(
    grants: &Grants,
    tokens: &T,
    client: &reqwest::Client,
    pinned: Option<&str>,
    provider: Provider,
    row: &StaleWebhook,
    shutdown: &CancellationToken,
) -> bool {
    let id = provider.id();
    let outcome = tokio::select! {
        biased;
        () = shutdown.cancelled() => return false,
        outcome = tokens.resolve(&row.workspace_id, provider, None) => outcome,
    };
    let auth = match outcome {
        TokenLookup::Ready(auth) => auth,
        TokenLookup::Retryable(reason) | TokenLookup::Permanent(reason) => {
            tracing::warn!(
                provider = id,
                reason,
                event = "connector_webhook_refresh_token_skipped"
            );
            return false;
        }
    };
    let Some(refresher) = refresher_for(provider, row.external_account_id.clone(), auth.token)
    else {
        return false;
    };
    let extended = tokio::select! {
        biased;
        () = shutdown.cancelled() => return false,
        extended = refresher.refresh(client, pinned, &row.webhook_id) => extended,
    };
    if !extended {
        return false;
    }
    match grants
        .set_install_webhook_id(
            &row.workspace_id,
            provider,
            &row.external_account_id,
            &row.webhook_id,
        )
        .await
    {
        Ok(_) => true,
        Err(fault) => {
            let code = fault.code();
            tracing::warn!(provider = id, error_code = %code, event = "connector_webhook_refresh_stamp_failed");
            false
        }
    }
}

/// Runs the dynamic-webhook refresh loop until `shutdown` is cancelled.
pub(super) async fn run_refresh_loop<T: TokenSource>(
    grants: Grants,
    tokens: T,
    client: reqwest::Client,
    shutdown: CancellationToken,
) {
    run_refresh_loop_with(
        SWEEP_INITIAL_DELAY,
        SWEEP_INTERVAL,
        grants,
        tokens,
        client,
        shutdown,
    )
    .await;
}

pub(super) async fn run_refresh_loop_with<T: TokenSource>(
    initial_delay: Duration,
    interval: Duration,
    grants: Grants,
    tokens: T,
    client: reqwest::Client,
    shutdown: CancellationToken,
) {
    let mut tick = tokio::time::interval_at(Instant::now() + initial_delay, interval);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            () = shutdown.cancelled() => return,
            _ = tick.tick() => {
                let _ = refresh_due_webhooks(&grants, &tokens, &client, None, af_core::clock::now(), &shutdown).await;
            }
        }
    }
}
