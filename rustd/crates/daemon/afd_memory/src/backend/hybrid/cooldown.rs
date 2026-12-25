//! Leaves a provider whose account is out of quota alone for a while.
//!
//! A refused call costs a round trip and cannot succeed until a person adds
//! credit or changes the key. After one such refusal every call under that key
//! is held back; once the wait is over a single call goes out to ask again.

use std::hash::{BuildHasher as _, RandomState};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use af_crypto::secret::SecretString;
use tokio::time::Instant;

use crate::backend::{BackendError, QUOTA_COOLDOWN};

/// The one refusal in force, if any. Each daemon replica keeps its own.
#[derive(Debug, Default)]
pub(super) struct QuotaCooldown {
    refused: Mutex<Option<Refused>>,
    /// Seeded per process, so a fingerprint says nothing about its key.
    hasher: RandomState,
}

/// The key that was refused, and when it may be tried again.
#[derive(Debug, Clone, Copy)]
struct Refused {
    key: u64,
    until: Instant,
}

impl QuotaCooldown {
    /// How much longer `key` waits at `now`, or `None` when its call may go
    /// out. The first call past the wait is the probe: the next one waits until
    /// it has settled, or a whole cooldown if it never does. A changed key was
    /// never refused, so it goes out at once.
    pub(super) fn wait(&self, key: &SecretString, now: Instant) -> Option<Duration> {
        let key = self.fingerprint(key);
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        let held = refused.as_mut().filter(|held| held.key == key)?;
        let wait = held.until.saturating_duration_since(now);
        if wait.is_zero() {
            held.until = now + QUOTA_COOLDOWN;
            return None;
        }
        Some(wait)
    }

    /// Takes in how a call under `key` ended: a refusal for quota starts the
    /// cooldown, any other reply ends it, and no reply says nothing of quota.
    pub(super) fn settle<T>(
        &self,
        key: &SecretString,
        now: Instant,
        ended: &Result<T, BackendError>,
    ) {
        let key = self.fingerprint(key);
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        match ended {
            Ok(_) => *refused = refused.filter(|held| held.key != key),
            Err(failure) if failure.quota_wait().is_some() => {
                *refused = Some(Refused {
                    key,
                    until: now + QUOTA_COOLDOWN,
                });
            }
            Err(BackendError::Http { .. } | BackendError::Decode(_)) => {
                *refused = refused.filter(|held| held.key != key);
            }
            Err(_) => {}
        }
    }

    fn fingerprint(&self, key: &SecretString) -> u64 {
        self.hasher.hash_one(key.expose())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT_OF_QUOTA: BackendError = BackendError::Http {
        status: 429,
        provider_code: Some("insufficient_quota"),
    };

    fn key(text: &str) -> SecretString {
        SecretString::new(text.to_owned())
    }

    /// A cooldown `first` was just refused under, at the returned instant.
    fn refused(first: &SecretString) -> (QuotaCooldown, Instant) {
        let (cooldown, now) = (QuotaCooldown::default(), Instant::now());
        assert_eq!(cooldown.wait(first, now), None, "nothing was refused yet");
        cooldown.settle::<()>(first, now, &Err(OUT_OF_QUOTA));
        (cooldown, now)
    }

    // Value: protects=an account with no credit is asked once per cooldown;
    // fails_when=the wait is not kept, two calls probe at once, or a refused
    // probe opens the way; seam=the gate every provider call passes.
    #[tokio::test]
    async fn a_refused_key_waits_then_sends_one_probe() {
        let first = key("sk-first");
        let (cooldown, now) = refused(&first);
        let half = QUOTA_COOLDOWN / 2;
        assert_eq!(cooldown.wait(&first, now + half), Some(half));

        let over = now + QUOTA_COOLDOWN;
        assert_eq!(cooldown.wait(&first, over), None, "the probe goes out");
        assert_eq!(cooldown.wait(&first, over), Some(QUOTA_COOLDOWN));

        cooldown.settle::<()>(&first, over, &Err(OUT_OF_QUOTA));
        assert_eq!(cooldown.wait(&first, over), Some(QUOTA_COOLDOWN));
        cooldown.settle(&first, over, &Ok(()));
        assert_eq!(cooldown.wait(&first, over), None, "an answer ends it");
    }

    // Value: protects=a new key works the moment it is saved; fails_when=the
    // cooldown outlives the key it was refused under; seam=the same gate.
    #[tokio::test]
    async fn a_changed_key_does_not_wait() {
        let (first, second) = (key("sk-first"), key("sk-second"));
        let (cooldown, now) = refused(&first);

        assert_eq!(cooldown.wait(&second, now), None);
        cooldown.settle(&second, now, &Ok(()));

        assert_eq!(
            cooldown.wait(&first, now),
            Some(QUOTA_COOLDOWN),
            "the new key's answer says nothing of the old account"
        );
    }

    // Value: protects=credit is noticed as soon as the provider says anything
    // else; fails_when=a probe that met a rate limit holds every call back for
    // another whole cooldown, or silence is taken for an answer; seam=the gate.
    #[tokio::test]
    async fn any_other_reply_ends_the_wait_and_silence_does_not() {
        let first = key("sk-first");
        let (cooldown, now) = refused(&first);
        cooldown.settle::<()>(&first, now, &Err(BackendError::Timeout));
        assert_eq!(cooldown.wait(&first, now), Some(QUOTA_COOLDOWN));

        let busy = BackendError::Http {
            status: 429,
            provider_code: Some("rate_limit_exceeded"),
        };
        cooldown.settle::<()>(&first, now, &Err(busy));
        assert_eq!(cooldown.wait(&first, now), None);
    }

    // Value: protects=an outage or a busy provider keeps its own retries;
    // fails_when=a failure that is not about quota holds every call back;
    // seam=the same gate.
    #[tokio::test]
    async fn only_a_refusal_for_quota_starts_a_wait() {
        let first = key("sk-first");
        let cooldown = QuotaCooldown::default();
        let now = Instant::now();
        for failure in [
            BackendError::Timeout,
            BackendError::Unauthorized,
            BackendError::Http {
                status: 429,
                provider_code: Some("rate_limit_exceeded"),
            },
            BackendError::Http {
                status: 429,
                provider_code: None,
            },
        ] {
            cooldown.settle::<()>(&first, now, &Err(failure.clone()));
            assert_eq!(cooldown.wait(&first, now), None, "{failure}");
        }
    }
}
