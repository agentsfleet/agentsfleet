//! Provider-agnostic renewal of expiring dynamic webhooks.
//!
//! Sleeps until the next webhook is due, and looks again no later than a
//! webhook made meanwhile could be. Each renewal is claimed with an atomic
//! `FOR UPDATE SKIP LOCKED` metadata lease, so replicas never race a
//! single-use OAuth refresh token.

use std::time::Duration;

use af_core::clock::{Clock, before, elapsed};
use afd_app::webhook_reg::REGISTRATION_TIMEOUT;
use afd_app::{Grants, Provider, StaleWebhook, refresher_for};
use afd_outbound::{TokenLookup, TokenSource};
use jiff::Timestamp;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::credentials::EXCHANGE_TIMEOUT;

/// Supervised background task name for dynamic webhook TTL renewal.
pub(super) const WEBHOOK_REFRESH_WORKER: &str = "app:webhook_refresh";

/// How long after a renewal that failed it is tried again, by whichever replica
/// comes to it, so a vendor that is down is not asked in a loop. Also the wait
/// after a read of what is due that Postgres did not answer.
// not a limit: background retry pace for failed webhook renewal; 15 days of headroom before expiry
pub(super) const RETRY_AFTER: Duration = Duration::from_hours(1);

/// The wait before what is due is read again when some still is: another
/// replica holds it, or it was past [`CLAIM_BATCH_LIMIT`].
const NEXT_BATCH_AFTER: Duration = Duration::from_mins(1);

/// Webhooks one replica claims in a pass: they are renewed one after another,
/// and a claim held past [`RETRY_AFTER`] would be taken by another replica.
const CLAIM_BATCH_LIMIT: i64 = 50;
// The longest one renewal takes: a token exchange, then the vendor's renewal.
const _: () = assert!(
    CLAIM_BATCH_LIMIT.unsigned_abs()
        * (EXCHANGE_TIMEOUT.as_secs() + REGISTRATION_TIMEOUT.as_secs())
        < RETRY_AFTER.as_secs()
);

/// Each provider whose webhooks expire, and how old one is when it is renewed.
fn expiring() -> impl Iterator<Item = (Provider, Duration)> {
    Provider::ALL.iter().filter_map(|&provider| {
        let age = provider.event_ingress()?.refresh_after_secs?;
        Some((provider, Duration::from_secs(age.unsigned_abs())))
    })
}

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
    for (provider, age) in expiring() {
        if ctx.shutdown.is_cancelled() {
            break;
        }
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
    let lease_cutoff = before(now, RETRY_AFTER);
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
                "app_webhook_refresh_claim_failed",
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
        let (provider, event) = (provider.id(), "app_webhooks_refreshed");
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
    let auth = match ctx.tokens.resolve(&row.tenant_id, None, provider).await {
        TokenLookup::Ready(auth) => auth,
        TokenLookup::Retryable(reason) | TokenLookup::Permanent(reason) => {
            let (provider, event) = (provider.id(), "app_webhook_refresh_token_skipped");
            tracing::warn!(provider, reason, event);
            return false;
        }
    };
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
            &row.tenant_id,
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
                "app_webhook_refresh_stamp_failed",
            );
            tracing::warn!(provider, error_code, event);
            false
        }
    }
}

/// How long until a webhook is due: none is due sooner than it is old enough,
/// so a sleep of that long misses none a person connects meanwhile. `None`
/// when no provider's webhooks expire.
pub(super) async fn next_wait(grants: &Grants, now: Timestamp) -> Option<Duration> {
    let mut wait: Option<Duration> = None;
    for (provider, age) in expiring() {
        let until = match grants
            .next_webhook_refresh(provider, age, RETRY_AFTER)
            .await
        {
            Ok(due) => due.map_or(age, |due| elapsed(now, due).min(age)),
            Err(fault) => {
                let (provider, error_code, event) = (
                    provider.id(),
                    fault.code().as_str(),
                    "app_webhook_refresh_due_failed",
                );
                tracing::warn!(provider, error_code, event);
                RETRY_AFTER
            }
        };
        wait = Some(wait.map_or(until, |wait| wait.min(until)));
    }
    wait
}

/// Renews each dynamic webhook when it is due until `shutdown` is cancelled.
///
/// `pinned` stands in for every vendor's own address in tests.
pub(super) async fn run_refresh_loop<T: TokenSource>(
    grants: Grants,
    tokens: T,
    client: reqwest::Client,
    pinned: Option<String>,
    clock: impl Clock,
    shutdown: CancellationToken,
) {
    let mut soonest = Duration::ZERO;
    loop {
        let wait = next_wait(&grants, clock.now()).await;
        let until = wait.map(|wait| Instant::now() + wait.max(soonest));
        tokio::select! {
            biased;
            () = shutdown.cancelled() => return,
            () = afd_bus::sleep_until_some(until) => {}
        }
        let now = clock.now();
        refresh_due_webhooks(&grants, &tokens, &client, pinned.as_deref(), now, &shutdown).await;
        soonest = NEXT_BATCH_AFTER;
    }
}
