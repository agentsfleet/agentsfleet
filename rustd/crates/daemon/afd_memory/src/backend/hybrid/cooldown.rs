//! Leaves a provider alone for a while after it turns a key away.
//!
//! A key whose account has no credit, or that the provider refuses, fails
//! every call until a person adds credit or changes it. After one such refusal
//! every call under that key is held back; once the wait is over a single call
//! goes out to ask again.

use std::hash::{BuildHasher as _, RandomState};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use af_crypto::secret::SecretString;
use tokio::time::Instant;

use crate::backend::{BackendError, Held, KEY_COOLDOWN};

/// The one refusal in force, if any. Each daemon replica keeps its own.
#[derive(Debug, Default)]
pub(super) struct KeyCooldown {
    refused: Mutex<Option<Refused>>,
    /// Seeded per process, so a fingerprint says nothing about its key.
    hasher: RandomState,
}

/// The key that was refused, and when it may be tried again.
#[derive(Debug, Clone, Copy)]
struct Refused {
    key: u64,
    until: Instant,
    held: Held,
}

impl KeyCooldown {
    /// How much longer `key` waits at `now` and why, or `None` when its call may
    /// go out. The first call past the wait is the probe: the next one waits until
    /// it has settled, or a whole cooldown if it never does. A changed key was
    /// never refused, so it goes out at once.
    pub(super) fn wait(&self, key: &SecretString, now: Instant) -> Option<(Duration, Held)> {
        let key = self.fingerprint(key);
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        let held = refused.as_mut().filter(|held| held.key == key)?;
        let wait = held.until.saturating_duration_since(now);
        if wait.is_zero() {
            held.until = now + KEY_COOLDOWN;
            return None;
        }
        Some((wait, held.held))
    }

    /// Takes in how one provider call under `key` ended: a key turned away
    /// starts the cooldown, any other reply ends it, and no reply says nothing
    /// about the key.
    pub(super) fn settle<T>(
        &self,
        key: &SecretString,
        now: Instant,
        ended: &Result<T, BackendError>,
    ) {
        let key = self.fingerprint(key);
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        let taken =
            |refused: &mut Option<Refused>| *refused = refused.filter(|held| held.key != key);
        let Err(failure) = ended else {
            return taken(&mut refused);
        };
        match (failure.held(), failure) {
            // Nothing was sent, or nothing came back.
            (
                _,
                BackendError::CoolingDown { .. }
                | BackendError::Timeout
                | BackendError::Transport(_)
                | BackendError::Datastore { .. }
                | BackendError::Unavailable(_),
            ) => {}
            (Some(held), _) => {
                *refused = Some(Refused {
                    key,
                    until: now + KEY_COOLDOWN,
                    held,
                });
            }
            (None, _) => taken(&mut refused),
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

    /// How long `key` still waits, whatever the reason.
    fn waits(cooldown: &KeyCooldown, key: &SecretString, now: Instant) -> Option<Duration> {
        cooldown.wait(key, now).map(|(wait, _why)| wait)
    }

    fn key(text: &str) -> SecretString {
        SecretString::new(text.to_owned())
    }

    /// A cooldown `first` was just refused under, at the returned instant.
    fn refused(first: &SecretString) -> (KeyCooldown, Instant) {
        let (cooldown, now) = (KeyCooldown::default(), Instant::now());
        assert_eq!(
            waits(&cooldown, first, now),
            None,
            "nothing was refused yet"
        );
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
        let half = KEY_COOLDOWN / 2;
        assert_eq!(waits(&cooldown, &first, now + half), Some(half));

        let over = now + KEY_COOLDOWN;
        assert_eq!(waits(&cooldown, &first, over), None, "the probe goes out");
        assert_eq!(waits(&cooldown, &first, over), Some(KEY_COOLDOWN));

        cooldown.settle::<()>(&first, over, &Err(OUT_OF_QUOTA));
        assert_eq!(waits(&cooldown, &first, over), Some(KEY_COOLDOWN));
        cooldown.settle(&first, over, &Ok(()));
        assert_eq!(waits(&cooldown, &first, over), None, "an answer ends it");
    }

    // Value: protects=a provider that is still down gets one call when the wait
    // ends, however many ask at once; fails_when=two callers read the wait as
    // over before either starts the next one; seam=the gate the searches and
    // the ingest worker share.
    #[test]
    fn many_callers_at_the_end_of_the_wait_send_one_probe() {
        const CALLERS: usize = 16;
        let first = key("sk-first");
        let (cooldown, now) = refused(&first);
        let over = now + KEY_COOLDOWN;
        let gate = std::sync::Barrier::new(CALLERS);

        let went_out = std::thread::scope(|scope| {
            let callers: Vec<_> = (0..CALLERS)
                .map(|_| {
                    scope.spawn(|| {
                        gate.wait();
                        waits(&cooldown, &first, over).is_none()
                    })
                })
                .collect();
            let joined = callers.into_iter().map(std::thread::ScopedJoinHandle::join);
            joined.filter(|sent| matches!(sent, Ok(true))).count()
        });

        assert_eq!(went_out, 1);
    }

    // Value: protects=a new key works the moment it is saved; fails_when=the
    // cooldown outlives the key it was refused under; seam=the same gate.
    #[tokio::test]
    async fn a_changed_key_does_not_wait() {
        let (first, second) = (key("sk-first"), key("sk-second"));
        let (cooldown, now) = refused(&first);

        assert_eq!(waits(&cooldown, &second, now), None);
        cooldown.settle(&second, now, &Ok(()));

        assert_eq!(
            waits(&cooldown, &first, now),
            Some(KEY_COOLDOWN),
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
        assert_eq!(waits(&cooldown, &first, now), Some(KEY_COOLDOWN));

        let busy = BackendError::Http {
            status: 429,
            provider_code: Some("rate_limit_exceeded"),
        };
        cooldown.settle::<()>(&first, now, &Err(busy));
        assert_eq!(waits(&cooldown, &first, now), None);

        cooldown.settle::<()>(&first, now, &Err(OUT_OF_QUOTA));
        let unreadable = BackendError::BadResponse("embedding dimension mismatch".into());
        cooldown.settle::<()>(&first, now, &Err(unreadable));
        assert_eq!(waits(&cooldown, &first, now), None, "a reply came");
    }

    // Value: protects=a mistyped key does not cost every queued turn a refused
    // call; fails_when=a refused key is asked again at once, or a new key
    // waits out the old one's refusal; seam=the same gate.
    #[tokio::test]
    async fn a_refused_key_is_held_like_an_empty_account() {
        let (first, second) = (key("sk-first"), key("sk-second"));
        let (cooldown, now) = (KeyCooldown::default(), Instant::now());
        let refusal = BackendError::Http {
            status: 401,
            provider_code: Some("invalid_api_key"),
        };

        cooldown.settle::<()>(&first, now, &Err(refusal));

        let held = Some((KEY_COOLDOWN, Held::KeyRefused));
        assert_eq!(cooldown.wait(&first, now), held);
        assert_eq!(cooldown.wait(&second, now), None);
    }

    // Value: protects=an outage or a busy provider keeps its own retries;
    // fails_when=a failure that is not about quota holds every call back;
    // seam=the same gate.
    #[tokio::test]
    async fn only_a_key_turned_away_starts_a_wait() {
        let first = key("sk-first");
        let cooldown = KeyCooldown::default();
        let now = Instant::now();
        for failure in [
            BackendError::Timeout,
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
            assert_eq!(waits(&cooldown, &first, now), None, "{failure}");
        }
    }
}
