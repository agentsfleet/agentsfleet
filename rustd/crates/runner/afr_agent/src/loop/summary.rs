//! The thread's saved summary a fresh fleet chat opens on, and saves next.

use super::context;
use crate::engine::AgentRun;
use crate::error::Result;

/// The thread's saved summary `run` opens on and saves over.
pub(super) async fn saved_summary(
    run: &AgentRun<'_>,
    fixed: &str,
) -> Result<Option<context::Saved>> {
    if !loads_summary(run) {
        return Ok(None);
    }
    let policy = &run.run.policy;
    let (model, pinned) = context::digests(
        &policy.context.model,
        policy.inference.as_ref(),
        policy.model_context_tokens,
        fixed,
    )?;
    if let Some(loaded) = run.run.compaction.as_ref() {
        return Ok(Some(context::Saved::from_loaded(
            loaded.clone(),
            &run.run.run_id,
            model,
            pinned,
        )));
    }
    Ok(context::Saved::load(run.verbs, &run.run.run_id, model, pinned).await)
}

/// Whether `run` opens on its thread's saved summary: a fresh fleet chat's
/// root only. A task's run opens on its own saved conversation, and a
/// recovered root resumes its own saved history.
fn loads_summary(run: &AgentRun<'_>) -> bool {
    run.run.event.event_type == af_wire::turn::TurnKind::Chat
        && run.run.durable_task.is_none()
        && run.recovered_turn.is_none()
}
