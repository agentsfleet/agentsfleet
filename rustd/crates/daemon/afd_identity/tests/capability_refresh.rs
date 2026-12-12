//! Refresh races, repeated outages, and revocation through the public resolver.

use afd_auth::capability::CapabilitySource;
use afd_auth::error::Unavailable;
use afd_auth::scope::{ScopeSet, parse_claim};
use afd_identity::capability::{DEFAULT_STALE_CEILING, DEFAULT_TTL};
use afd_identity::error::ClaimUnavailable;

use crate::support::ONE_MS;
use crate::support::capability::{CLAIM, resolver, subject, warm, wave};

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

#[tokio::test]
async fn evict_clears_fresh_and_stale_and_blocks_inflight_repopulation() {
    let (resolver, _) = resolver();
    warm(&resolver).await;
    let who = subject();

    // Immediate eviction drops both fresh and stale caches.
    resolver.evict(&who).await;
    resolver.source().answer(Err(ClaimUnavailable::Unreachable));
    resolver.source().release.add_permits(1);
    assert_eq!(resolver.capabilities(&who).await, Err(Unavailable));

    // Eviction while a provider claim is in flight must reject pre-eviction scopes for both
    // the initiator (T1) and any post-eviction coalesced waiter (T2), retrying fresh post-eviction.
    resolver.source().answer(Ok(CLAIM.to_owned()));
    let before_calls = resolver
        .source()
        .calls
        .load(std::sync::atomic::Ordering::SeqCst);
    let t1_resolver = resolver.clone();
    let t1_who = who.clone();
    let t1 = tokio::spawn(async move { t1_resolver.capabilities(&t1_who).await });
    while resolver
        .source()
        .calls
        .load(std::sync::atomic::Ordering::SeqCst)
        == before_calls
    {
        tokio::task::yield_now().await;
    }
    resolver.evict(&who).await;

    // T2 arrives after eviction completes and coalesces onto T1's in-flight waiter.
    let t2_resolver = resolver.clone();
    let t2_who = who.clone();
    let t2 = tokio::spawn(async move { t2_resolver.capabilities(&t2_who).await });
    tokio::task::yield_now().await;

    // Post-eviction retries observe UnknownSubject; release T1's pre-eviction call and retry.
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
}
