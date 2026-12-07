//! The outbound HTTP clients boot opens, built before anything is spawned.
//!
//! Each is its own pool, because a pool is what a client is: the broker holds
//! its exchange client privately, so sharing it would let a slow connector
//! exchange take the slots a credential mint needs, and the delivery worker
//! runs beside the plane rather than through it. The three that carry a
//! vendor's credential are direct and bounded (`afd_identity::direct`); the
//! storage client is direct and resolves through the address guard
//! (`super::guarded`); the scheduler's is bounded and honours an environment
//! proxy, as its default client did. One that will not build refuses boot here, before a socket is
//! opened or a worker started, rather than standing in a default client.

use std::time::Duration;

use crate::config::tuning::{Tuning, seconds};
use crate::error::BootFailure;

/// Every outbound client boot hands on, one pool per surface.
#[derive(Debug)]
pub(super) struct Clients {
    /// Checkpoint storage and GitHub, behind the address guard.
    pub(super) storage: reqwest::Client,
    /// The credential broker's vendor token exchanges.
    pub(super) broker: reqwest::Client,
    /// The plane's connector token exchange, site listing and interim Slack posts.
    pub(super) plane: reqwest::Client,
    /// The answer-delivery worker's vendor calls.
    pub(super) outbound: reqwest::Client,
    /// The external scheduler's management calls.
    pub(super) schedule: reqwest::Client,
}

impl Clients {
    /// Builds every client this deployment sends through.
    ///
    /// # Errors
    /// [`BootFailure::HttpClient`] when any of them will not build.
    pub(super) fn open(tuning: &Tuning, schedule_timeout: Duration) -> Result<Self, BootFailure> {
        let exchange_timeout = seconds(tuning.credentials.exchange_timeout_seconds);
        let slack = tuning.slack_deadlines();
        let outbound_timeout = exchange_timeout.max(slack.post).max(slack.answer_check);
        Self::open_with(
            tuning.checkpoint.http_client_timeout,
            exchange_timeout,
            outbound_timeout,
            schedule_timeout,
            crate::credentials::vendor_exchange_client,
            crate::credentials::schedule_client,
        )
    }

    /// [`Self::open`] over the two builders, so a test can hand in one that
    /// refuses without breaking a real TLS backend.
    fn open_with(
        storage_timeout: Duration,
        exchange_timeout: Duration,
        outbound_timeout: Duration,
        schedule_timeout: Duration,
        vendor: impl Fn(Duration) -> reqwest::Result<reqwest::Client>,
        schedule: impl FnOnce(Duration) -> reqwest::Result<reqwest::Client>,
    ) -> Result<Self, BootFailure> {
        Ok(Self {
            storage: super::guarded::storage_client(storage_timeout)?,
            broker: vendor(exchange_timeout)?,
            plane: vendor(outbound_timeout)?,
            outbound: vendor(outbound_timeout)?,
            schedule: schedule(schedule_timeout)?,
        })
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a test asserts by panicking; the restriction set is for the daemon"
    )]

    use std::time::Duration;

    use super::Clients;
    use crate::config::tuning::Tuning;
    use crate::error::BootFailure;

    /// A builder failure, raised the way a refused build raises one: a request
    /// whose URL will not parse fails in the same `reqwest::Error` type.
    fn refused(_timeout: Duration) -> reqwest::Result<reqwest::Client> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the client only builds a request that fails to parse; it never sends"
        )]
        let failure = reqwest::Client::new()
            .get("not a url")
            .build()
            .expect_err("a URL with no scheme does not build");
        Err(failure)
    }

    #[test]
    fn a_vendor_client_that_cannot_build_refuses_boot() {
        let timeout = Duration::from_secs(10);
        let refusal = Clients::open_with(
            timeout,
            timeout,
            timeout,
            timeout,
            refused,
            crate::credentials::schedule_client,
        )
        .expect_err("a vendor client that will not build refuses boot");

        assert!(matches!(refusal, BootFailure::HttpClient(_)), "{refusal:?}");
        assert_eq!(refusal.phase(), "http_client");
        assert_eq!(
            refusal.code(),
            af_core::error_code::INTERNAL_OPERATION_FAILED
        );
        assert!(
            std::error::Error::source(&refusal).is_some(),
            "the builder's own reason is the cause a boot log walks to"
        );
    }

    #[test]
    fn a_scheduler_client_that_cannot_build_refuses_boot() {
        let timeout = Duration::from_secs(10);
        let refusal = Clients::open_with(
            timeout,
            timeout,
            timeout,
            timeout,
            crate::credentials::vendor_exchange_client,
            refused,
        )
        .expect_err("a scheduler client that will not build refuses boot");

        assert!(matches!(refusal, BootFailure::HttpClient(_)), "{refusal:?}");
    }

    #[test]
    fn the_real_builders_build_every_client() {
        assert!(
            Clients::open(&Tuning::default(), afd_cron::qstash::CALL_BUDGET).is_ok(),
            "the real builders build"
        );
    }
}
