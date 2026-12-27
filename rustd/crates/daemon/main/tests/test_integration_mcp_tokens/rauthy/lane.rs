//! Opens the lane's one Rauthy for a test, sharing its signing key.

use std::time::Duration;

use af_core::env::{EnvSource as _, ProcessEnv};
use tokio::sync::{RwLock, RwLockWriteGuard};

use super::client::Rauthy;

/// Shared by every test of this process that uses the lane's Rauthy, and held
/// alone by the one that rotates its signing key: a token Rauthy signs during a
/// rotation can name a key it has not published yet, which every daemon refuses.
static SIGNING_KEY: RwLock<()> = RwLock::const_new(());

impl Rauthy {
    /// The lane's Rauthy, whose signing key no test rotates while this lives.
    pub(super) async fn from_lane() -> Self {
        Self {
            _signing_key: Some(SIGNING_KEY.read().await),
            ..Self::client()
        }
    }

    /// The lane's Rauthy for a test that rotates its signing key, which no
    /// other test uses until the guard drops.
    pub(super) async fn to_rotate() -> (Self, RwLockWriteGuard<'static, ()>) {
        let alone = SIGNING_KEY.write().await;
        (Self::client(), alone)
    }

    fn client() -> Self {
        let read = |name: &str| {
            ProcessEnv
                .get(name)
                .expect("TEST_RAUTHY_URL and TEST_RAUTHY_SECRET, set by make test-integration")
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "Rauthy test client sets User-Agent (required on password grant), 30s timeout for parallel Argon2id hashing, and keeps Rauthy's redirects for tests to read"
        )]
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("agentsfleet-integration-test/1.0")
            .timeout(Duration::from_secs(30))
            .build()
            .expect("Rauthy HTTP client");
        Self {
            client,
            base: read("TEST_RAUTHY_URL"),
            secret: read("TEST_RAUTHY_SECRET"),
            _signing_key: None,
        }
    }
}
