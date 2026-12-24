//! The three windows a capability answer lives in, and the one it dies in.
//!
//! The cache's policy is observable from outside — the claim source is a seam
//! and the clock is injected — so the tests sit in `tests/` like everything
//! else.
//!
//! What is being pinned is a set of choices that are easy to get backwards:
//! a provider outage must not look like a demotion, a person the provider has
//! forgotten must not look like an outage, and neither must be cached the way
//! the other is.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::clock::{Clock, FixedClock};
use af_core::id::Uuid7;
use afd_auth::authenticate::Registry;
use afd_auth::capability::CapabilitySource;
use afd_auth::mock::{MockAccounts, MockRunners, MockVerifier};
use afd_auth::plane::Plane;
use afd_auth::principal::Subject;
use afd_auth::scope::{Scope, ScopeSet, parse_claim};
use afd_auth::verifier::{TokenUse, VerifiedClaims};
use afd_identity::ProviderCapabilities;
use afd_identity::capability::{ClaimSource, DEFAULT_STALE_CEILING, DEFAULT_TTL};
use afd_identity::error::ClaimUnavailable;

use crate::support::signing::TENANT;
use crate::support::{CLOCK_ORIGIN, ONE_MS};

const CLAIM: &str = "fleet:admin billing:read";

fn subject() -> Subject {
    Subject::new("user_2aXyTest").expect("a non-blank subject")
}

fn block_on<F: Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a current-thread runtime")
        .block_on(future)
}

/// A provider whose answer and availability a test drives.
#[derive(Debug)]
struct Provider {
    answer: std::sync::Mutex<Result<String, ClaimUnavailable>>,
    calls: AtomicUsize,
}

impl Provider {
    fn answering(claim: &str) -> Self {
        Self {
            answer: std::sync::Mutex::new(Ok(claim.to_owned())),
            calls: AtomicUsize::new(0),
        }
    }

    const fn failing(reason: ClaimUnavailable) -> Self {
        Self {
            answer: std::sync::Mutex::new(Err(reason)),
            calls: AtomicUsize::new(0),
        }
    }

    fn set(&self, answer: Result<String, ClaimUnavailable>) {
        *self
            .answer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = answer;
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }
}

impl ClaimSource for Provider {
    fn claim(
        &self,
        _subject: &Subject,
    ) -> impl Future<Output = Result<String, ClaimUnavailable>> + Send {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let answer = self
            .answer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        std::future::ready(answer)
    }
}

fn clock_at(at: jiff::Timestamp) -> Arc<FixedClock> {
    Arc::new(FixedClock::at(at))
}

fn resolver(
    source: Provider,
    clock: Arc<FixedClock>,
) -> (ProviderCapabilities<Provider>, Arc<FixedClock>) {
    let capabilities = ProviderCapabilities::with_windows(
        source,
        Arc::clone(&clock) as Arc<dyn Clock>,
        DEFAULT_TTL,
        DEFAULT_STALE_CEILING,
    );
    (capabilities, clock)
}

// ── Fresh ────────────────────────────────────────────────────────────────

/// Inside the freshness window the provider is not asked again.
#[test]
fn test_a_fresh_answer_is_served_without_asking_the_provider() {
    let (capabilities, clock) = resolver(Provider::answering(CLAIM), clock_at(CLOCK_ORIGIN));

    let first = block_on(capabilities.capabilities(&subject())).expect("the provider answers");
    assert_eq!(first, parse_claim(CLAIM));
    assert!(first.contains(Scope::FleetRead), "the ladder expands");

    clock.advance(DEFAULT_TTL.saturating_sub(ONE_MS));
    let second = block_on(capabilities.capabilities(&subject())).expect("still fresh");

    assert_eq!(second, first);
    assert_eq!(
        capabilities.source().calls(),
        1,
        "one call inside the window"
    );
}

/// Past the freshness window the provider is asked again, and a narrowing
/// reaches the caller.
///
/// The whole point of resolving rather than granting: narrowing someone at the
/// provider narrows every credential they hold, with no deploy and no backfill.
#[test]
fn test_narrowing_at_the_provider_reaches_the_next_request() {
    let (capabilities, clock) = resolver(Provider::answering(CLAIM), clock_at(CLOCK_ORIGIN));
    block_on(capabilities.capabilities(&subject())).expect("the provider answers");

    capabilities
        .source()
        .set(Ok(Scope::FleetRead.wire().to_owned()));
    clock.advance(DEFAULT_TTL + ONE_MS);

    let narrowed = block_on(capabilities.capabilities(&subject())).expect("re-resolved");
    assert_eq!(narrowed, parse_claim(Scope::FleetRead.wire()));
    assert!(
        !narrowed.contains(Scope::BillingRead),
        "what the provider took away is gone"
    );
    assert_eq!(capabilities.source().calls(), 2);
}

/// An app a person let in loses its tools once they lose their scopes, though
/// its own token still grants both.
#[test]
fn a_narrowed_person_loses_tools_after_the_capability_window() {
    let (capabilities, clock) = resolver(
        Provider::answering("fleet:read fleet:write"),
        clock_at(CLOCK_ORIGIN),
    );
    let app = Registry::new(
        Plane::Mcp,
        MockRunners::new(),
        MockAccounts::new().with_subject(
            &subject(),
            Uuid7::parse(TENANT).expect("the fixture tenant is canonical"),
        ),
        capabilities.clone(),
        MockVerifier::accepting(VerifiedClaims {
            subject: subject(),
            tenant: None,
            workspace_scope: None,
            scope_claim: Some("fleet:read fleet:write".into()),
            issued_for: TokenUse::McpGrant,
            profile: None,
        }),
    );
    let held = || {
        block_on(app.authenticate_header("Bearer fixture-app-token"))
            .expect("the token itself stays good")
            .scopes()
    };
    assert_eq!(held(), parse_claim("fleet:write"));

    capabilities.source().set(Ok(String::new()));
    clock.advance(DEFAULT_TTL + ONE_MS);

    assert_eq!(held(), ScopeSet::EMPTY);
}

// ── Stale, and the ceiling ───────────────────────────────────────────────

/// A warm entry survives a provider outage, up to the ceiling.
///
/// Refusing every terminal during a vendor blip is worse than acting on
/// capabilities that are minutes old.
#[test]
fn test_a_stale_answer_survives_an_outage_within_the_ceiling() {
    let (capabilities, clock) = resolver(Provider::answering(CLAIM), clock_at(CLOCK_ORIGIN));
    block_on(capabilities.capabilities(&subject())).expect("warm the entry");

    capabilities
        .source()
        .set(Err(ClaimUnavailable::Unreachable));
    clock.advance(DEFAULT_TTL + ONE_MS);

    let served = block_on(capabilities.capabilities(&subject()))
        .expect("a warm entry beats refusing every terminal");
    assert_eq!(served, parse_claim(CLAIM));
    let served_again = block_on(capabilities.capabilities(&subject()))
        .expect("the next failed refresh still has the warm claim");
    assert_eq!(served_again, served);
}

/// Past the ceiling the caller is refused, never handed an empty set.
///
/// An empty set here would read to an operator as a demotion they never
/// received — and would be indistinguishable from a person the provider has
/// forgotten, which is a permanent condition rather than a transient one.
#[test]
fn test_past_the_ceiling_the_caller_is_refused_rather_than_emptied() {
    let (capabilities, clock) = resolver(Provider::answering(CLAIM), clock_at(CLOCK_ORIGIN));
    block_on(capabilities.capabilities(&subject())).expect("warm the entry");

    capabilities
        .source()
        .set(Err(ClaimUnavailable::Unreachable));
    clock.advance(DEFAULT_STALE_CEILING + ONE_MS);

    block_on(capabilities.capabilities(&subject()))
        .expect_err("past the ceiling a claim could contradict an unconfirmable revocation");
}

/// A cold subject with no reachable provider is an outage, not an empty grant.
#[test]
fn test_a_cold_subject_with_no_provider_is_an_outage() {
    let (capabilities, _clock) = resolver(
        Provider::failing(ClaimUnavailable::Unreachable),
        clock_at(CLOCK_ORIGIN),
    );
    block_on(capabilities.capabilities(&subject())).expect_err("nothing warm, and nothing to ask");
}

// ── The person the provider has forgotten ────────────────────────────────

/// An unknown subject resolves to no capabilities — an ANSWER, not an outage.
///
/// The credential outlived the person. Every gate refuses them by name, which
/// is what should happen; telling a terminal to retry would be telling it to
/// retry something that will never work again.
#[test]
fn test_a_subject_the_provider_does_not_know_resolves_to_nothing() {
    let (capabilities, _clock) = resolver(
        Provider::failing(ClaimUnavailable::UnknownSubject),
        clock_at(CLOCK_ORIGIN),
    );

    let resolved =
        block_on(capabilities.capabilities(&subject())).expect("an answer, not a failure");
    assert_eq!(resolved, ScopeSet::EMPTY);
}

/// And that answer is NOT cached.
///
/// A deletion is permanent and needs no cache; a transient miss must not blank
/// a live operator for a whole freshness window. So the next request asks
/// again — which is the behaviour that lets a person come back.
#[test]
fn test_an_unknown_subject_is_not_cached() {
    let (capabilities, _clock) = resolver(
        Provider::failing(ClaimUnavailable::UnknownSubject),
        clock_at(CLOCK_ORIGIN),
    );
    block_on(capabilities.capabilities(&subject())).expect("empty, not an error");

    // The provider learns about them again — a restored backup, a replayed
    // webhook — and the very next request must see it.
    capabilities.source().set(Ok(CLAIM.to_owned()));
    let resolved = block_on(capabilities.capabilities(&subject())).expect("asked again");

    assert_eq!(resolved, parse_claim(CLAIM));
    assert_eq!(
        capabilities.source().calls(),
        2,
        "an unknown subject must not occupy the cache"
    );
}

/// Distinct subjects do not share an entry.
///
/// A cache keyed loosely enough to collide two people would be the worst
/// possible bug in this file, so it is stated rather than assumed.
#[test]
fn test_two_subjects_resolve_independently() {
    let (capabilities, _clock) = resolver(Provider::answering(CLAIM), clock_at(CLOCK_ORIGIN));
    let first = Subject::new("user_first").expect("non-blank");
    let second = Subject::new("user_second").expect("non-blank");

    block_on(capabilities.capabilities(&first)).expect("the provider answers");
    capabilities
        .source()
        .set(Ok(Scope::FleetRead.wire().to_owned()));
    let other = block_on(capabilities.capabilities(&second)).expect("a separate lookup");

    assert_eq!(other, parse_claim(Scope::FleetRead.wire()));
    assert_eq!(capabilities.source().calls(), 2, "two subjects, two calls");
}
