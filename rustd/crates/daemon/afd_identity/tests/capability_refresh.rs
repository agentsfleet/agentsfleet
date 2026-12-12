//! Refresh races, repeated outages, and revocation through the public resolver.

use std::sync::atomic::Ordering;

use afd_auth::capability::CapabilitySource;
use afd_auth::error::Unavailable;
use afd_auth::principal::Subject;
use afd_auth::scope::{ScopeSet, parse_claim};
use afd_identity::ProviderCapabilities;
use afd_identity::capability::{DEFAULT_STALE_CEILING, DEFAULT_TTL, MAX_CACHED_SUBJECTS};
use afd_identity::error::ClaimUnavailable;

use crate::support::ONE_MS;
use crate::support::capability::{
    CLAIM, ClaimProvider, resolver, resolver_with_windows, subject, warm, wave,
};

#[tokio::test]
async fn concurrent_cold_requests_share_one_provider_answer() {
    let (resolver, _) = resolver();
    for answer in wave(&resolver, false, 1).await {
        assert_eq!(answer, Ok(parse_claim(CLAIM)));
    }
}

#[tokio::test]
async fn distinct_subjects_can_fetch_while_other_subjects_are_blocked() {
    let (resolver, _) = resolver();
    for answer in wave(&resolver, true, 100).await {
        assert_eq!(answer, Ok(parse_claim(CLAIM)));
    }
}

#[tokio::test]
async fn concurrent_refreshes_all_receive_the_narrowed_claim() {
    let (resolver, clock) = resolver();
    warm(&resolver).await;
    resolver.source().answer(Ok("fleet:read".to_owned()));
    clock.advance(DEFAULT_TTL + ONE_MS);
    for answer in wave(&resolver, false, 2).await {
        assert_eq!(answer, Ok(parse_claim("fleet:read")));
    }
}

#[tokio::test]
async fn concurrent_failed_refreshes_all_retain_the_stale_claim() {
    let (resolver, clock) = resolver();
    warm(&resolver).await;
    resolver.source().answer(Err(ClaimUnavailable::Unreachable));
    clock.advance(DEFAULT_TTL + ONE_MS);
    for answer in wave(&resolver, false, 2).await {
        assert_eq!(answer, Ok(parse_claim(CLAIM)));
    }
    for answer in wave(&resolver, false, 3).await {
        assert_eq!(answer, Ok(parse_claim(CLAIM)));
    }
}

#[tokio::test]
async fn failed_refreshes_never_extend_the_stale_ceiling() {
    let (resolver, clock) = resolver();
    warm(&resolver).await;
    resolver.source().answer(Err(ClaimUnavailable::Unreachable));
    clock.advance(DEFAULT_TTL + ONE_MS);
    resolver.source().release.add_permits(2);
    assert_eq!(
        resolver.capabilities(&subject()).await,
        Ok(parse_claim(CLAIM))
    );
    clock.advance(DEFAULT_STALE_CEILING);
    assert_eq!(resolver.capabilities(&subject()).await, Err(Unavailable));
}

#[tokio::test]
async fn a_deleted_subject_cannot_recover_old_scopes_during_an_outage() {
    let (resolver, clock) = resolver();
    warm(&resolver).await;
    clock.advance(DEFAULT_TTL + ONE_MS);
    resolver.source().release.add_permits(2);
    resolver
        .source()
        .answer(Err(ClaimUnavailable::UnknownSubject));
    assert_eq!(resolver.capabilities(&subject()).await, Ok(ScopeSet::EMPTY));
    resolver.source().answer(Err(ClaimUnavailable::Unreachable));
    assert_eq!(resolver.capabilities(&subject()).await, Err(Unavailable));
}

#[tokio::test]
async fn a_cancelled_refresh_preserves_the_stale_claim() {
    let (resolver, clock) = resolver();
    warm(&resolver).await;
    clock.advance(DEFAULT_TTL + ONE_MS);
    let who = subject();
    let mut request = Box::pin(resolver.capabilities(&who));
    std::future::poll_fn(|context| {
        assert!(request.as_mut().poll(context).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(request);
    resolver.source().answer(Err(ClaimUnavailable::Unreachable));
    resolver.source().release.add_permits(1);
    assert_eq!(resolver.capabilities(&who).await, Ok(parse_claim(CLAIM)));
}

async fn spawn_parked(
    resolver: &ProviderCapabilities<ClaimProvider>,
    who: &Subject,
) -> Result<tokio::task::JoinHandle<Result<ScopeSet, Unavailable>>, tokio::sync::AcquireError> {
    let parked = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let resolver = resolver.clone();
    let who = who.clone();
    let ready = std::sync::Arc::clone(&parked);
    let handle = tokio::spawn(async move {
        let mut request = std::pin::pin!(resolver.capabilities(&who));
        let mut signalled = false;
        std::future::poll_fn(|context| {
            let result = request.as_mut().poll(context);
            if !signalled && result.is_pending() {
                signalled = true;
                ready.add_permits(1);
            }
            result
        })
        .await
    });
    parked.acquire().await?.forget();
    Ok(handle)
}

#[tokio::test]
async fn evict_clears_fresh_and_stale_and_blocks_inflight_repopulation()
-> Result<(), Box<dyn std::error::Error>> {
    let (resolver, _) = resolver();
    warm(&resolver).await;
    let who = subject();

    // Immediate eviction drops both fresh and stale caches.
    resolver.evict(&who).await;
    resolver.source().answer(Err(ClaimUnavailable::Unreachable));
    resolver.source().release.add_permits(1);
    assert_eq!(resolver.capabilities(&who).await, Err(Unavailable));

    // Eviction while a provider claim is in flight rejects pre-eviction scopes for both
    // the initiator (T1) and a post-eviction coalesced waiter (T2), retrying post-eviction.
    resolver.source().answer(Ok(CLAIM.to_owned()));
    let before = resolver.source().calls.load(Ordering::SeqCst);
    let t1 = spawn_parked(&resolver, &who).await?;
    assert_eq!(resolver.source().calls.load(Ordering::SeqCst), before + 1);
    resolver.evict(&who).await;

    // T2 arrives after eviction completes and deterministically coalesces onto T1.
    let t2 = spawn_parked(&resolver, &who).await?;
    assert_eq!(resolver.source().calls.load(Ordering::SeqCst), before + 1);

    resolver
        .source()
        .answer(Err(ClaimUnavailable::UnknownSubject));
    resolver.source().release.add_permits(3);
    assert_eq!(t1.await.ok(), Some(Ok(ScopeSet::EMPTY)));
    assert_eq!(t2.await.ok(), Some(Ok(ScopeSet::EMPTY)));

    // Neither fresh nor stale cache was populated with pre-eviction scopes.
    resolver.source().answer(Err(ClaimUnavailable::Unreachable));
    resolver.source().release.add_permits(1);
    assert_eq!(resolver.capabilities(&who).await, Err(Unavailable));
    Ok(())
}

#[tokio::test]
async fn repeated_evictions_during_retries_fail_closed_unavailable()
-> Result<(), Box<dyn std::error::Error>> {
    let (resolver, _) = resolver();
    let who = subject();
    let task = spawn_parked(&resolver, &who).await?;
    resolver.source().entered.acquire().await?.forget();
    assert_eq!(resolver.source().calls.load(Ordering::SeqCst), 1);

    // First eviction forces retry #2; wait deterministically for attempt #2 to enter claim().
    resolver.evict(&who).await;
    resolver.source().release.add_permits(1);
    resolver.source().entered.acquire().await?.forget();
    assert_eq!(resolver.source().calls.load(Ordering::SeqCst), 2);

    // Second eviction exhausts the bounded retry loop and fails closed.
    resolver.evict(&who).await;
    resolver.source().release.add_permits(1);
    assert_eq!(task.await.ok(), Some(Err(Unavailable)));
    Ok(())
}

#[tokio::test]
async fn evicting_another_subject_does_not_disrupt_inflight_refresh()
-> Result<(), Box<dyn std::error::Error>> {
    let (resolver, _) = resolver();
    let who = subject();
    let other = Subject::new("user_other_evicted")?;
    let task = spawn_parked(&resolver, &who).await?;
    resolver.evict(&other).await;
    resolver.source().release.add_permits(1);
    assert_eq!(task.await.ok(), Some(Ok(parse_claim(CLAIM))));
    assert_eq!(resolver.source().calls.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn post_eviction_resolve_retains_full_fresh_and_stale_windows()
-> Result<(), Box<dyn std::error::Error>> {
    let ttl = std::time::Duration::from_millis(100);
    let ceiling = std::time::Duration::from_millis(600);
    let (resolver, clock) = resolver_with_windows(ttl, ceiling);
    let who = subject();
    resolver.evict(&who).await;

    // gstack-timing-ok: moka::future::Cache time_to_live reads std::time::Instant
    // with no public mock clock; 600ms ceiling + 350ms/300ms sleeps leave 300ms of
    // CI scheduling headroom while crossing the original 600ms eviction window.
    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
    clock.advance(std::time::Duration::from_millis(350));
    resolver.source().release.add_permits(1);
    assert_eq!(resolver.capabilities(&who).await, Ok(parse_claim(CLAIM)));

    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    clock.advance(ttl.saturating_sub(ONE_MS));
    assert_eq!(resolver.capabilities(&who).await, Ok(parse_claim(CLAIM)));
    assert_eq!(resolver.source().calls.load(Ordering::SeqCst), 1);

    clock.advance(ONE_MS + ONE_MS);
    resolver.source().answer(Err(ClaimUnavailable::Unreachable));
    resolver.source().release.add_permits(1);
    assert_eq!(resolver.capabilities(&who).await, Ok(parse_claim(CLAIM)));
    assert_eq!(resolver.source().calls.load(Ordering::SeqCst), 2);
    Ok(())
}

#[tokio::test]
async fn eviction_table_overflow_advances_floor_and_blocks_pre_eviction_fetch()
-> Result<(), Box<dyn std::error::Error>> {
    let (resolver, _) = resolver();
    let who = subject();
    let inflight = spawn_parked(&resolver, &who).await?;
    resolver.source().entered.acquire().await?.forget();

    // Evict `who`, then evict more than MAX_CACHED_SUBJECTS distinct subjects so
    // Moka drops `who` from the LRU `evictions` map under `RemovalCause::Size`
    // and advances `eviction_floor`.
    resolver.evict(&who).await;
    for idx in 0..(MAX_CACHED_SUBJECTS + 256) {
        let filler = Subject::new(&format!("user_overflow_{idx}"))?;
        resolver.evict(&filler).await;
    }

    // Release the pre-eviction fetch and the retry; the retry sees UnknownSubject.
    resolver
        .source()
        .answer(Err(ClaimUnavailable::UnknownSubject));
    resolver.source().release.add_permits(2);
    assert_eq!(inflight.await.ok(), Some(Ok(ScopeSet::EMPTY)));
    assert_eq!(resolver.source().calls.load(Ordering::SeqCst), 2);
    Ok(())
}
