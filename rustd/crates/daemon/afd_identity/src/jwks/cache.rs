//! Single-flight JWKS refresh with a bounded outage grace period.
//! Failed fetches retain the last confirmed set without renewing its age.

use std::sync::Arc;
use std::time::Duration;

use af_core::clock::{Clock, after};
use afd_auth::verifier::VerifyError;
use jiff::Timestamp;

use crate::error::Result;
use crate::jwks::key_set::JwkKeySet;
use crate::jwks::source::KeySetSource;

/// How long a fetched key set is served without asking again.
///
/// Six hours, matching `docs/AUTH.md`'s "Cached for 6 h, refreshed on `kid`
/// miss".
// limit: AU03
pub const DEFAULT_TTL: Duration = Duration::from_hours(6);

/// Maximum outage tolerance after the normal refresh window.
// limit: AU03
pub const STALE_GRACE: Duration = Duration::from_mins(15);

/// Shortest interval between fetch ATTEMPTS, successful or not.
///
/// It bounds two different storms with one number: key-id misses during a
/// rotation, and retries while the provider is down. The six-hour refresh is
/// always far above it, so it only ever bites the miss path.
// limit: AU03
pub const REFRESH_MIN_INTERVAL: Duration = Duration::from_secs(30);

/// Why a refresh was attempted. Carried for the log line, and to decide whether
/// a set that is already fresh makes the attempt unnecessary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    /// The held set is older than its time-to-live, or there is none.
    Expired,
    /// The held set is fresh but does not carry the key a token named.
    KeyIdMiss,
}

/// A held key set and when it was fetched.
#[derive(Debug, Clone)]
struct Held {
    keys: Arc<JwkKeySet>,
    fetched_at: Timestamp,
}

/// The key set this verifier holds, and the policy for replacing it.
#[derive(Debug)]
pub(crate) struct KeyCache<S> {
    source: S,
    clock: Arc<dyn Clock>,
    ttl: Duration,
    stale_grace: Duration,
    refresh_min_interval: Duration,
    /// The held set, replaced whole: a verification reads it without waiting.
    held: tokio::sync::watch::Sender<Option<Held>>,
    /// The single-flight gate. Held across the fetch, while `held` stays readable,
    /// so a cache hit never queues behind a slow provider.
    flight: tokio::sync::Mutex<LastAttempt>,
}

/// When the last fetch was attempted, guarded by the flight gate.
#[derive(Debug, Clone, Copy)]
struct LastAttempt(Option<Timestamp>);

impl<S: KeySetSource> KeyCache<S> {
    /// Builds a cache over `source`.
    pub(crate) fn new(
        source: S,
        clock: Arc<dyn Clock>,
        config: &super::verifier::VerifierConfig,
    ) -> Self {
        Self {
            source,
            clock,
            ttl: config.ttl,
            stale_grace: config.stale_grace,
            refresh_min_interval: config.refresh_min_interval,
            held: tokio::sync::watch::Sender::new(None),
            flight: tokio::sync::Mutex::new(LastAttempt(None)),
        }
    }

    /// The source, for a test to count fetches against.
    pub(crate) const fn source(&self) -> &S {
        &self.source
    }

    /// Resolves the key `kid` names, refreshing at most once.
    ///
    /// # Errors
    /// [`VerifyError::KeyNotFound`] when a refreshed set still does not carry
    /// the key — a token signed by a key the issuer never published.
    /// [`VerifyError::KeySetUnavailable`] when there is no set to serve at all.
    pub(crate) async fn resolve(&self, kid: &str) -> Result<Arc<JwkKeySet>, VerifyError> {
        let reason = {
            let held = self.held.borrow();
            match held.as_ref() {
                None => Reason::Expired,
                Some(entry) if !self.is_fresh(entry) => Reason::Expired,
                Some(entry) if entry.keys.find(kid).is_some() => {
                    // The overwhelmingly common path: fresh, and it has the
                    // key. A shared borrow, so concurrent verifications never
                    // serialize on each other.
                    return Ok(Arc::clone(&entry.keys));
                }
                // Fresh, and the key is not in it. The issuer publishes a new
                // key before it signs with it, so this usually means our set
                // is simply behind.
                Some(_) => Reason::KeyIdMiss,
            }
        };

        self.refresh(reason).await;

        // A failed refresh never renews the last confirmation timestamp.
        let held = self
            .held
            .borrow()
            .as_ref()
            .map(|entry| (Arc::clone(&entry.keys), entry.fetched_at));
        let Some((keys, fetched_at)) = held else {
            return Err(VerifyError::KeySetUnavailable);
        };
        let ceiling = self.ttl.saturating_add(self.stale_grace);
        if self.clock.now() > after(fetched_at, ceiling) {
            return Err(VerifyError::KeySetUnavailable);
        }
        if keys.find(kid).is_none() {
            return Err(VerifyError::KeyNotFound);
        }
        Ok(keys)
    }

    /// Fetches and installs a key set, or leaves the previous one in place.
    ///
    /// Public so the daemon can call it at boot: a key set this daemon cannot verify
    /// against must refuse startup rather than 401 every OIDC token while
    /// `ak_` API keys keep working.
    ///
    /// # Errors
    /// [`VerifyError::KeySetUnavailable`] when the fetch or the parse failed.
    pub(crate) async fn prime(&self) -> Result<Arc<JwkKeySet>, VerifyError> {
        self.fetch_and_install().await?;
        let held = self.held.borrow();
        held.as_ref()
            .map(|entry| Arc::clone(&entry.keys))
            .ok_or(VerifyError::KeySetUnavailable)
    }

    /// Whether `entry` is within its time-to-live.
    fn is_fresh(&self, entry: &Held) -> bool {
        self.clock.now() <= after(entry.fetched_at, self.ttl)
    }

    /// One flight at a time, rate-limited, and never fatal.
    ///
    /// Returns nothing: every caller's next move is the same — read whatever is
    /// held — so a failure here is a log line and not a decision. That is the
    /// stale-serve policy expressed as a signature.
    async fn refresh(&self, reason: Reason) {
        let entered = self.clock.now();
        let mut last = self.flight.lock().await;

        // Another flight may have refreshed while this one waited for the gate.
        if reason == Reason::Expired && self.held_is_fresh() {
            return;
        }
        if let LastAttempt(Some(previous)) = *last
            && entered < after(previous, self.refresh_min_interval)
        {
            // Rate-limited. The caller serves whatever set we still hold, which
            // is the same thing it would do after a failed fetch.
            return;
        }
        *last = LastAttempt(Some(entered));

        if let Err(err) = self.fetch_and_install().await {
            // Hoisted out of the macro: with `tracing`'s `log` feature enabled
            // across this workspace, a call inside an event field compiles
            // twice and llvm-cov reports the dead copy. See the note beside
            // `tracing` in the workspace manifest.
            let cause = err.to_string();
            let reason = format!("{reason:?}");
            {
                let (event, message) = (
                    &"jwks_refresh_failed",
                    format_args!(
                        "refresh failed; the last confirmed key set remains subject to its age ceiling"
                    ),
                );
                tracing::warn!(message, cause, reason, event);
            };
        }
    }

    /// Whether the held set is within its time-to-live.
    fn held_is_fresh(&self) -> bool {
        self.held
            .borrow()
            .as_ref()
            .is_some_and(|entry| self.is_fresh(entry))
    }

    /// Reads the source and replaces the held set, or changes nothing.
    ///
    /// A failed fetch or an unparseable document leaves the previous set in
    /// place, deliberately: emptying it would turn a provider blip into every
    /// token failing at once, which is strictly worse than keys that are stale.
    async fn fetch_and_install(&self) -> Result<(), VerifyError> {
        let raw = self.source.fetch().await?;
        let parsed = JwkKeySet::parse(&raw)?;
        let rejected = parsed.rejected();
        if rejected > 0 {
            let usable = parsed.len();
            {
                let (event, message) = (
                    &"jwks_keys_declined",
                    format_args!("the issuer published keys this daemon cannot verify against"),
                );
                tracing::warn!(message, rejected, usable, event);
            };
        }
        let fetched_at = self.clock.now();
        self.held.send_replace(Some(Held {
            keys: Arc::new(parsed),
            fetched_at,
        }));
        Ok(())
    }
}
