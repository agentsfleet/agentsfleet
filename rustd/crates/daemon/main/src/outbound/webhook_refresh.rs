//! Provider-agnostic periodic renewal of expiring dynamic webhooks.
//!
//! Starts 5 minutes after boot (keeping startup idle windows at zero queries
//! while preventing daily deploys from starving renewal) and sweeps hourly
//! using atomic `FOR UPDATE SKIP LOCKED` metadata leases so multi-replica
//! rollouts never race single-use OAuth refresh tokens.

use std::time::Duration;

use af_core::clock::before;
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

const _: () = assert!(SWEEP_INITIAL_DELAY.as_secs() < SWEEP_INTERVAL.as_secs());

/// Maximum stale webhook rows claimed per replica sweep.
const CLAIM_BATCH_LIMIT: i64 = 50;

pub(super) struct RefreshCtx<'a, T> {
    pub(super) grants: &'a Grants,
    pub(super) tokens: &'a T,
    pub(super) client: &'a reqwest::Client,
    pub(super) pinned: Option<&'a str>,
    pub(super) shutdown: &'a CancellationToken,
}

/// Runs a single multi-replica-safe refresh pass across every connector with
/// finite-TTL webhooks, checking `shutdown` between rows without aborting an
/// in-flight single-use OAuth token rotation.
pub(super) async fn refresh_due_webhooks<T: TokenSource>(
    grants: &Grants,
    tokens: &T,
    client: &reqwest::Client,
    pinned: Option<&str>,
    now: Timestamp,
    shutdown: &CancellationToken,
) -> usize {
    let ctx = RefreshCtx {
        grants,
        tokens,
        client,
        pinned,
        shutdown,
    };
    let mut total = 0_usize;
    for &provider in Provider::ALL {
        if ctx.shutdown.is_cancelled() {
            break;
        }
        let Some(age_secs) = provider
            .event_ingress()
            .and_then(|ingress| ingress.refresh_after_secs)
        else {
            continue;
        };
        let age = Duration::from_secs(age_secs.unsigned_abs());
        total = total.saturating_add(refresh_provider_webhooks(&ctx, provider, now, age).await);
    }
    total
}

async fn refresh_provider_webhooks<T: TokenSource>(
    ctx: &RefreshCtx<'_, T>,
    provider: Provider,
    now: Timestamp,
    age: Duration,
) -> usize {
    let cutoff = before(now, age);
    let lease_cutoff = before(now, SWEEP_INTERVAL);
    let claimed = tokio::select! {
        biased;
        () = ctx.shutdown.cancelled() => return 0,
        res = ctx.grants.claim_stale_webhooks(provider, cutoff, lease_cutoff, now, CLAIM_BATCH_LIMIT) => res,
    };
    let stale = match claimed {
        Ok(rows) => rows,
        Err(fault) => {
            let (provider, error_code, event) = (
                provider.id(),
                fault.code().as_str(),
                "connector_webhook_refresh_claim_failed",
            );
            tracing::warn!(provider, error_code, event);
            return 0;
        }
    };
    let mut refreshed = 0_usize;
    for row in stale {
        if ctx.shutdown.is_cancelled() {
            break;
        }
        if refresh_one_webhook(ctx, provider, &row).await {
            refreshed = refreshed.saturating_add(1);
        }
    }
    if refreshed > 0 {
        let (provider, event) = (provider.id(), "connector_webhooks_refreshed");
        tracing::info!(provider, refreshed, event);
    }
    refreshed
}

pub(super) async fn refresh_one_webhook<T: TokenSource>(
    ctx: &RefreshCtx<'_, T>,
    provider: Provider,
    row: &StaleWebhook,
) -> bool {
    // Never cancel `tokens.resolve()` mid-flight: Atlassian single-use refresh
    // tokens must finish writing the rotated secret to `vault.secrets`.
    let auth = match ctx.tokens.resolve(&row.workspace_id, provider, None).await {
        TokenLookup::Ready(auth) => auth,
        TokenLookup::Retryable(reason) | TokenLookup::Permanent(reason) => {
            let (provider, error_code, event) = (
                provider.id(),
                af_core::error_code::CONNECTOR_OAUTH_EXCHANGE_FAILED.as_str(),
                "connector_webhook_refresh_token_skipped",
            );
            tracing::warn!(provider, error_code, reason, event);
            return false;
        }
    };
    if ctx.shutdown.is_cancelled() {
        return false;
    }
    let Some(refresher) = refresher_for(provider, row.external_account_id.clone(), auth.token)
    else {
        return false;
    };
    if !refresher
        .refresh(ctx.client, ctx.pinned, &row.webhook_id)
        .await
    {
        return false;
    }
    match ctx
        .grants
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
            let (provider, error_code, event) = (
                provider.id(),
                fault.code().as_str(),
                "connector_webhook_refresh_stamp_failed",
            );
            tracing::warn!(provider, error_code, event);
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
