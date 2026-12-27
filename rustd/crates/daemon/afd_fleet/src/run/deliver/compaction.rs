//! Saved chat compaction summary and sequence watermark read at run issue.

use af_wire::policy::ExecutionPolicy;

use super::ContextConn;
use crate::run::Issued;
use crate::run::pull::{CheckedFleetWork, RunService};

impl RunService {
    /// Loads saved chat compaction only for fresh chat runs without a turn checkpoint resume.
    pub(super) async fn load_optional_chat_compaction(
        &self,
        conn: &mut ContextConn<'_>,
        checked: &CheckedFleetWork,
        issued: &Issued,
        has_turn_resume: bool,
        policy: &ExecutionPolicy<'_>,
    ) -> (Option<af_wire::context::ContextLoadResponse>, Option<i64>) {
        if issued.task.is_none()
            && checked.event_type == af_wire::turn::TurnKind::Chat
            && !has_turn_resume
        {
            self.load_chat_compaction(conn, checked, policy).await
        } else {
            (None, None)
        }
    }

    /// Best-effort saved chat compaction summary and sequence watermark.
    pub(super) async fn load_chat_compaction(
        &self,
        conn: &mut ContextConn<'_>,
        checked: &CheckedFleetWork,
        policy: &ExecutionPolicy<'_>,
    ) -> (Option<af_wire::context::ContextLoadResponse>, Option<i64>) {
        let fleet = &checked.acquired.fleet_id;
        let Ok(connection) = conn.get().await else {
            return (None, None);
        };
        let Ok(checkpoint) = afd_turns::context::Repository::new(connection, fleet.clone())
            .load()
            .await
        else {
            return (None, None);
        };
        let scope = afd_turns::context::fleet_identity(fleet);
        let after_sequence = checkpoint
            .as_ref()
            .filter(|saved| {
                chat_compaction_identity(&scope, &checked.installed.name, policy)
                    .is_some_and(|identity| saved.belongs_to(&identity))
            })
            .and_then(|saved| i64::try_from(saved.covered_through).ok());
        let response = af_wire::context::ContextLoadResponse {
            scope,
            resource_version: checkpoint.as_ref().map_or(0, |s| s.generation),
            checkpoint: checkpoint
                .as_ref()
                .and_then(|s| serde_json::to_value(s).ok()),
        };
        (Some(response), after_sequence)
    }
}

/// The `af_context::Identity` the runner computes for a fresh fleet chat run.
fn chat_compaction_identity(
    scope: &str,
    fleet_name: &str,
    policy: &ExecutionPolicy<'_>,
) -> Option<af_context::Identity> {
    let measured = serde_json::to_vec(&(
        af_wire::context::CHAT_ESTIMATOR,
        policy.context.model.as_ref(),
        policy.inference.as_ref(),
        policy.model_context_tokens,
    ))
    .ok()?;
    let fixed = af_wire::context::fixed_chat_prompt(fleet_name);
    Some(af_context::Identity {
        scope: scope.to_owned(),
        model: af_core::etag::sha256_hex(&measured),
        pinned: af_core::etag::sha256_hex(fixed.as_bytes()),
    })
}
