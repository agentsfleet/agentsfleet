//! One connection owner orchestrates existing runner and fleet services.
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

mod binding;
mod connection;
mod error;
mod observations;
mod operation;
mod registry;
mod scheduler;
mod service;
mod stream_headers;

use std::sync::Arc;

use af_core::clock::Clock;
use af_stream::Budget;
use afd_bus::{Handle, wake::Wake};
use afd_fleet::run::RunService;
use afd_runner::Runners;
use afd_sse::StreamLimit;
use tokio::time::Instant;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

pub use binding::ConnectionContext;
pub use error::{Error, Result};
pub use operation::Operation;

#[cfg(feature = "test-util")]
pub mod test_util;

#[cfg(test)]
mod fixture;
#[cfg(test)]
#[path = "gateway_tests.rs"]
mod tests;

/// Boot-selected handles; no service opens another pool or broker connection here.
pub struct GatewayDependencies {
    /// Recovery budgets resolved before registering native connections.
    pub recovery: RecoverySettings,
    /// Existing shared pool for gateway-owned recovery, cache and connection registration SQL.
    pub database: afd_db::Db,
    /// Host policy, liveness and guarded connection ownership.
    pub runners: Runners,
    /// Existing fleet placement, billing, activity and report owner.
    pub runs: RunService,
    /// The same bus used by every production publisher.
    pub bus: Handle,
    /// The same stream ceiling used by browser streams.
    pub stream_limit: StreamLimit,
    /// Validated per-replica notification capacity.
    pub wake: Wake,
    /// Per-replica frame budgets resolved and validated before accepting connections.
    pub frame_memory: af_stream::MemoryLimits,
    /// Wall time for identifiers and cached run expiry; timeouts use monotonic instants.
    pub wall_clock: Arc<dyn Clock>,
    /// Product completion events reuse the daemon's configured sink.
    pub analytics: af_observability::Analytics,
    /// The frame ceilings a runner is told when it connects.
    pub frames: FrameCeilings,
}

/// The largest frames the runner link carries, sent in every welcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameCeilings {
    /// Largest frame on the work, reports and progress streams.
    pub message_bytes: u32,
    /// Largest frame on the control stream.
    pub control_message_bytes: u32,
}

impl Default for FrameCeilings {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "both protocol ceilings are a few MiB, far below u32::MAX"
    )]
    fn default() -> Self {
        Self {
            message_bytes: af_wire::protocol::MESSAGE_BYTES_MAX as u32,
            control_message_bytes: af_wire::protocol::CONTROL_MESSAGE_BYTES_MAX as u32,
        }
    }
}

/// Bounded daemon scheduler work; one connection still owns one assignment at a time.
#[derive(Debug, Clone, Copy)]
pub struct RecoverySettings {
    /// Maximum active assignments across credited hosts.
    pub max_concurrent_assignments: std::num::NonZeroUsize,
    /// Initial wait between two broker subscription repairs.
    pub min_repair_backoff: std::time::Duration,
    /// The longest wait between two broker subscription repairs.
    pub max_repair_backoff: std::time::Duration,
    /// Extra deferred assignment pages scanned per host during recovery drain.
    pub extra_pages_per_host: usize,
    /// Initial backoff when re-opening a runner's NATS command subscription.
    pub command_resubscribe_min_backoff: std::time::Duration,
    /// Longest backoff when re-opening a runner's NATS command subscription.
    pub command_resubscribe_max_backoff: std::time::Duration,
}

impl Default for RecoverySettings {
    fn default() -> Self {
        const ASSIGNMENTS: std::num::NonZeroUsize = std::num::NonZeroUsize::new(8).unwrap();
        Self {
            max_concurrent_assignments: ASSIGNMENTS,
            min_repair_backoff: scheduler::REPAIR_BACKOFF_MIN,
            max_repair_backoff: scheduler::REPAIR_BACKOFF_MAX,
            extra_pages_per_host: scheduler::EXTRA_PAGES_PER_HOST,
            command_resubscribe_min_backoff: connection::COMMAND_RESUBSCRIBE_MIN,
            command_resubscribe_max_backoff: connection::COMMAND_RESUBSCRIBE_MAX,
        }
    }
}

impl std::fmt::Debug for GatewayDependencies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayDependencies")
            .finish_non_exhaustive()
    }
}

pub(crate) struct Inner {
    dependencies: GatewayDependencies,
    input_budget: Budget,
    output_budget: Budget,
    registry: Arc<registry::Registry>,
    tasks: TaskTracker,
    accounting_stop: CancellationToken,
}

/// Cloneable connection opening and shutdown owner for one daemon replica.
#[derive(Clone)]
pub struct Gateway {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Gateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gateway").finish_non_exhaustive()
    }
}

impl Gateway {
    /// Includes provisional openings, so shutdown counts work that has not entered the registry yet.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.inner.tasks.len()
    }

    /// Share immutable domain handles and one replica-wide frame budget.
    #[must_use]
    pub fn new(dependencies: GatewayDependencies) -> Self {
        let (input_budget, output_budget) = Budget::duplex(dependencies.frame_memory);
        Self {
            inner: Arc::new(Inner {
                dependencies,
                input_budget,
                output_budget,
                registry: Arc::new(registry::Registry::default()),
                tasks: TaskTracker::new(),
                accounting_stop: CancellationToken::new(),
            }),
        }
    }

    /// Own wake subscriptions, scheduling and the independent database backstop,
    /// until `stop`.
    ///
    /// # Errors
    /// None: a broker outage is repaired and never disables database recovery,
    /// and a failed probe or pass waits for the next wake.
    pub async fn run(&self, stop: CancellationToken) -> Result<()> {
        scheduler::run(self.clone(), stop).await;
        Ok(())
    }

    /// Stop assigning, finish accepted requests and close every connection by one deadline.
    ///
    /// # Errors
    /// Returns the drain timeout after cancelling any connection still serving.
    pub async fn drain(&self, deadline: Instant) -> Result<()> {
        self.inner.registry.begin_drain();
        self.inner.tasks.close();
        if let Err(source) = tokio::time::timeout_at(deadline, self.inner.tasks.wait()).await {
            self.inner.registry.cancel_all();
            self.inner.accounting_stop.cancel();
            return Err(error::ErrorKind::Timeout {
                operation: Operation::Drain,
                source,
            }
            .into());
        }
        Ok(())
    }
}

impl afd_http::services::RunnerStreams for Gateway {
    async fn open(
        &self,
        runner: afd_auth::principal::Runner,
        request: axum::extract::Request,
    ) -> axum::response::Response {
        match connection::open(self, runner, request).await {
            Ok(response) => response,
            Err(error) => {
                Self::observe(&error, Operation::Opening);
                error.response()
            }
        }
    }
}
