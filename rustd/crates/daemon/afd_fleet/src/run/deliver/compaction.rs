//! Saved chat compaction summary and sequence watermark read at run issue.

use af_wire::policy::ExecutionPolicy;
use af_wire::turn::TurnKind;

use super::ContextConn;
use crate::run::Issued;
use crate::run::pull::{CheckedFleetWork, RunService};

/// Whether a run is eligible for saved chat compaction state.
pub(super) const fn should_load_chat_compaction(
    issued: &Issued,
    event_type: TurnKind,
    has_turn_resume: bool,
) -> bool {
    issued.task.is_none() && matches!(event_type, TurnKind::Chat) && !has_turn_resume
}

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
        if should_load_chat_compaction(issued, checked.event_type, has_turn_resume) {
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
        let expected = chat_compaction_identity(&scope, &checked.installed.name, policy);
        assemble_chat_compaction(scope, expected.as_ref(), checkpoint.as_ref())
    }
}

/// Validates a stored compaction JSONB document (when present) and builds the
/// wire response plus validated `after_sequence` watermark.
///
/// Mirrors `afd_turns::context::Repository::load` + `load_chat_compaction`:
/// - `raw = None` yields `resource_version: 0, checkpoint: None` and no watermark.
/// - `raw = Some(doc)` that fails deserialization or `Checkpoint::validate_document`
///   yields `(None, None)`.
pub(super) fn decode_chat_compaction(
    scope: String,
    expected: Option<&af_context::Identity>,
    raw: Option<serde_json::Value>,
) -> (Option<af_wire::context::ContextLoadResponse>, Option<i64>) {
    let checkpoint = match raw {
        None => None,
        Some(doc) => {
            let Ok(parsed) = serde_json::from_value::<af_context::Checkpoint>(doc) else {
                return (None, None);
            };
            if parsed.validate_document().is_err() {
                return (None, None);
            }
            Some(parsed)
        }
    };
    assemble_chat_compaction(scope, expected, checkpoint.as_ref())
}

fn assemble_chat_compaction(
    scope: String,
    expected: Option<&af_context::Identity>,
    checkpoint: Option<&af_context::Checkpoint>,
) -> (Option<af_wire::context::ContextLoadResponse>, Option<i64>) {
    let after_sequence = checkpoint
        .filter(|saved| expected.is_some_and(|identity| saved.belongs_to(identity)))
        .and_then(|saved| i64::try_from(saved.covered_through).ok());
    let response = af_wire::context::ContextLoadResponse {
        scope,
        resource_version: checkpoint.map_or(0, |s| s.generation),
        checkpoint: checkpoint.and_then(|s| serde_json::to_value(s).ok()),
    };
    (Some(response), after_sequence)
}

/// The `af_context::Identity` the runner computes for a fresh fleet chat run.
pub(super) fn chat_compaction_identity(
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
