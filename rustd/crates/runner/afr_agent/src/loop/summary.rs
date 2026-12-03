//! The thread's saved summary a fresh root opens on, and whether it saves
//! the next one.

use super::context;
use crate::engine::AgentRun;
use crate::error::Result;

/// The thread's saved summary `run` opens on, read-only unless it saves.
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
    let saved = context::Saved::load(run.verbs, &run.run.run_id, model, pinned).await;
    Ok(saved.map(|saved| {
        if saves_summary(run) {
            saved
        } else {
            saved.read_only()
        }
    }))
}

/// Whether `run` opens on its thread's saved summary: a fresh root, a chat's
/// or a task's. A recovered root resumes its own saved history instead.
fn loads_summary(run: &AgentRun<'_>) -> bool {
    (run.run.event.event_type == af_wire::turn::TurnKind::Chat || run.run.durable_task.is_some())
        && run.recovered_durable_task.is_none()
        && run.recovered_turn.is_none()
}

/// Whether `run` saves the thread's next summary: a fleet chat's root only,
/// so a task's run reads the chat's memory and never rewrites it.
fn saves_summary(run: &AgentRun<'_>) -> bool {
    run.run.event.event_type == af_wire::turn::TurnKind::Chat
        && loads_summary(run)
        && run.run.durable_task.is_none()
}
