//! In-memory implementations of the five auth seams, for proving every branch.
//!
//! `M-TEST-UTIL`: gated behind the `test-util` feature, so a release build has
//! no constructor that can substitute a lookup or verifier that says yes to
//! everything.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use af_core::id::Uuid7;

use crate::account::AccountResolver;
use crate::api_key::{ApiKeyVerifier, ApiKeyVerifyError, VerifiedApiKey};
use crate::capability::CapabilitySource;
use crate::credential::Presented;
use crate::digest::Digest;
use crate::error::Unavailable;
use crate::plane::Plane;
use crate::principal::Subject;
use crate::runner::{RunnerLookup, RunnerRecord};
use crate::scope::ScopeSet;
use crate::verifier::{TokenVerifier, VerifiedClaims, VerifyError};

/// An in-memory runner lookup backed by a map, with a switch for the outage branch.
#[derive(Debug, Clone, Default)]
pub struct MockRunners {
    inner: Arc<Mutex<RunnerState>>,
}

#[derive(Debug, Default)]
struct RunnerState {
    runners: HashMap<String, RunnerRecord>,
    unavailable: bool,
    lookups: usize,
}

impl MockRunners {
    /// An empty runner lookup: every runner token is unknown.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Files `record` under the digest of `presented`.
    #[must_use]
    pub fn with_runner(self, presented: &Presented, record: RunnerRecord) -> Self {
        self.lock()
            .runners
            .insert(Digest::of(presented).as_str().to_owned(), record);
        self
    }

    /// Makes every later lookup report the datastore as unreachable.
    pub fn set_unavailable(&self, unavailable: bool) {
        self.lock().unavailable = unavailable;
    }

    /// How many runner lookups have been made.
    #[must_use]
    pub fn lookups(&self) -> usize {
        self.lock().lookups
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RunnerState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl RunnerLookup for MockRunners {
    fn resolve_runner(
        &self,
        digest: &Digest,
    ) -> impl Future<Output = Result<Option<RunnerRecord>, Unavailable>> + Send {
        let found = {
            let mut state = self.lock();
            state.lookups += 1;
            if state.unavailable {
                Err(Unavailable)
            } else {
                Ok(state.runners.get(digest.as_str()).cloned())
            }
        };
        std::future::ready(found)
    }
}

/// An in-memory account resolver backed by a map, with a switch for the outage branch.
#[derive(Debug, Clone, Default)]
pub struct MockAccounts {
    inner: Arc<Mutex<AccountState>>,
}

#[derive(Debug, Default)]
struct AccountState {
    subjects: HashMap<String, Uuid7>,
    unavailable: bool,
    lookups: usize,
}

impl MockAccounts {
    /// An empty account resolver: every subject is unknown.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Maps an identity-provider `subject` to its home `tenant`.
    #[must_use]
    pub fn with_subject(self, subject: &Subject, tenant: Uuid7) -> Self {
        self.lock()
            .subjects
            .insert(subject.as_str().to_owned(), tenant);
        self
    }

    /// Makes every later lookup report the datastore as unreachable.
    pub fn set_unavailable(&self, unavailable: bool) {
        self.lock().unavailable = unavailable;
    }

    /// How many account lookups have been made.
    #[must_use]
    pub fn lookups(&self) -> usize {
        self.lock().lookups
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, AccountState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl AccountResolver for MockAccounts {
    fn resolve_subject(
        &self,
        subject: &Subject,
    ) -> impl Future<Output = Result<Option<Uuid7>, Unavailable>> + Send {
        let found = {
            let mut state = self.lock();
            state.lookups += 1;
            if state.unavailable {
                Err(Unavailable)
            } else {
                Ok(state.subjects.get(subject.as_str()).cloned())
            }
        };
        std::future::ready(found)
    }
}

/// A capability source backed by a map, with a switch for the outage branch.
#[derive(Debug, Clone, Default)]
pub struct MockCapabilities {
    inner: Arc<Mutex<CapabilityState>>,
}

#[derive(Debug, Default)]
struct CapabilityState {
    claims: HashMap<String, ScopeSet>,
    unavailable: bool,
    resolves: usize,
}

impl MockCapabilities {
    /// A source that knows nobody: every subject resolves to the empty set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records what the provider holds for `subject`.
    #[must_use]
    pub fn with(self, subject: &Subject, scopes: ScopeSet) -> Self {
        self.lock()
            .claims
            .insert(subject.as_str().to_owned(), scopes);
        self
    }

    /// Makes every later resolve report the provider as unreachable.
    pub fn set_unavailable(&self, unavailable: bool) {
        self.lock().unavailable = unavailable;
    }

    /// How many resolves have been made.
    #[must_use]
    pub fn resolves(&self) -> usize {
        self.lock().resolves
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CapabilityState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl CapabilitySource for MockCapabilities {
    fn capabilities(
        &self,
        subject: &Subject,
    ) -> impl Future<Output = Result<ScopeSet, Unavailable>> + Send {
        let answer = {
            let mut state = self.lock();
            state.resolves += 1;
            if state.unavailable {
                Err(Unavailable)
            } else {
                Ok(state
                    .claims
                    .get(subject.as_str())
                    .copied()
                    .unwrap_or(ScopeSet::EMPTY))
            }
        };
        std::future::ready(answer)
    }
}

/// A verifier that answers from a script rather than a key set.
#[derive(Debug, Clone)]
pub struct MockVerifier {
    inner: Arc<Mutex<Result<VerifiedClaims, VerifyError>>>,
}

impl MockVerifier {
    /// A verifier that accepts every token with these claims.
    #[must_use]
    pub fn accepting(claims: VerifiedClaims) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Ok(claims))),
        }
    }

    /// A verifier that refuses every token for `reason`.
    #[must_use]
    pub fn refusing(reason: VerifyError) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Err(reason))),
        }
    }
}

impl TokenVerifier for MockVerifier {
    fn verify(
        &self,
        _plane: Plane,
        _presented: &Presented,
    ) -> impl Future<Output = Result<VerifiedClaims, VerifyError>> + Send {
        let answer = self
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        std::future::ready(answer)
    }
}

/// An in-memory API-key verifier for proving every `ak_` verification branch.
#[derive(Debug, Clone, Default)]
pub struct MockApiKeyVerifier {
    inner: Arc<Mutex<ApiKeyVerifierState>>,
}

#[derive(Debug, Default)]
struct ApiKeyVerifierState {
    outcomes: HashMap<String, Result<VerifiedApiKey, ApiKeyVerifyError>>,
    unavailable: bool,
    verifications: usize,
}

impl MockApiKeyVerifier {
    /// An empty verifier: every key returns [`ApiKeyVerifyError::Invalid`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a live API key secret that resolves to `verified`.
    #[must_use]
    pub fn with_key(self, raw: &str, verified: VerifiedApiKey) -> Self {
        self.lock().outcomes.insert(raw.to_owned(), Ok(verified));
        self
    }

    /// Registers a specific verification error for `raw`.
    #[must_use]
    pub fn with_error(self, raw: &str, error: ApiKeyVerifyError) -> Self {
        self.lock().outcomes.insert(raw.to_owned(), Err(error));
        self
    }

    /// Makes every later verification report the provider as unreachable.
    pub fn set_unavailable(&self, unavailable: bool) {
        self.lock().unavailable = unavailable;
    }

    /// How many verification attempts reached this mock.
    #[must_use]
    pub fn verifications(&self) -> usize {
        self.lock().verifications
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ApiKeyVerifierState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ApiKeyVerifier for MockApiKeyVerifier {
    fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> impl Future<Output = Result<VerifiedApiKey, ApiKeyVerifyError>> + Send {
        let answer = {
            let mut state = self.lock();
            state.verifications += 1;
            if state.unavailable {
                Err(ApiKeyVerifyError::Unavailable)
            } else {
                state
                    .outcomes
                    .get(presented.expose())
                    .cloned()
                    .unwrap_or(Err(ApiKeyVerifyError::Invalid))
            }
        };
        std::future::ready(answer)
    }
}
