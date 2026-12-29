//! Best-effort async memory ingestion enqueue after a turn settles.
//!
//! Runs after `Committed::Settled` commits so a slow or degraded memory queue
//! never delays or fails turn settlement. Every turn passes through the
//! workspace [`Scrub`] (reusing the one built before commit, or building it
//! lazily and failing closed if unavailable) before entering
//! `memory.ingest_jobs`.

use af_core::error_code::{Coded as _, Logged};
use af_secrets::Scrub;
use af_wire::turn::message_of;
use afd_memory::ScrubbedTurn;
use jiff::Timestamp;

use crate::run::{pull::RunService, settle::Reported};

/// Inputs projected from `commit_report` and report preparation for
/// post-commit memory ingestion.
pub(super) struct IngestInputs<'a> {
    pub(super) answer: &'a str,
    pub(super) turn_request_json: Option<&'a str>,
    pub(super) memory_publishes_workspace: bool,
    pub(super) now: Timestamp,
    pub(super) scrub: Option<&'a Scrub>,
}

impl RunService {
    /// Enqueues a settled turn into `memory.ingest_jobs` when an external
    /// semantic memory backend is attached. Never fails the report, and fails
    /// closed (skips enqueue) if a lazily built workspace scrubber cannot load.
    pub(super) async fn enqueue_memory_ingest(&self, run: &Reported, inputs: IngestInputs<'_>) {
        let Some(backend) = self.memories.backend() else {
            return;
        };
        if inputs.answer.trim().is_empty() || !backend.can_ingest().await {
            return;
        }
        match inputs.scrub {
            Some(scrub) => self.enqueue_with_scrubber(run, &inputs, scrub).await,
            None => match self
                .workspace_scrubber(&run.tenant_id, &run.workspace_id)
                .await
            {
                Ok(scrub) => self.enqueue_with_scrubber(run, &inputs, &scrub).await,
                Err(err) => {
                    let Logged { error_code, reason } = err.logged();
                    let turn_id = run.turn_id.as_str();
                    tracing::warn!(
                        error_code,
                        turn_id,
                        reason,
                        event = "memory_ingest_scrub_failed"
                    );
                }
            },
        }
    }

    async fn enqueue_with_scrubber(
        &self,
        run: &Reported,
        inputs: &IngestInputs<'_>,
        scrub: &Scrub,
    ) {
        let user_message = inputs
            .turn_request_json
            .map(message_of)
            .map_or_default(std::borrow::Cow::into_owned);
        let shared = if self.memories.uses_pool(self.runs.pool()) {
            inputs.memory_publishes_workspace
        } else {
            self.memories.publish_grant(&run.fleet_id).await
        };
        let scrubbed = ScrubbedTurn::scrub(
            run.turn_id.clone(),
            scrub,
            user_message,
            inputs.answer.to_owned(),
            shared,
        );
        if let Err(err) = self
            .memories
            .enqueue_turn(&run.workspace_id, &run.fleet_id, &scrubbed, inputs.now)
            .await
        {
            let (fleet_id, turn_id, reason) =
                (run.fleet_id.as_str(), run.turn_id.as_str(), err.to_string());
            tracing::warn!(
                fleet_id,
                turn_id,
                reason,
                event = "memory_ingest_enqueue_failed"
            );
        }
    }
}

#[cfg(test)]
#[path = "ingest_tests.rs"]
mod tests;
