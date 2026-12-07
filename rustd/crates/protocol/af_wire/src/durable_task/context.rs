//! One selected objective's immutable goal and current native cursors.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::{DurableTaskLimits, DurableTaskState, DurableTaskUsage};

/// Context for a task-bound run; ordinary runs omit this owner.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskContext<'a> {
    /// Native task identity; never selected by a tool result.
    #[serde(borrow)]
    pub durable_task_id: Cow<'a, str>,
    /// The name the fleet gave the task, which its run's instructions open with.
    #[serde(borrow)]
    pub title: Cow<'a, str>,
    /// Immutable source item required for attributable task effects.
    #[serde(borrow)]
    pub originating_item_id: Cow<'a, str>,
    /// Exact target selected by the native turn, never changed by recovered notes.
    pub target: super::DurableTaskTarget,
    /// Generation the next semantic transition must assess.
    pub generation: u64,
    /// Committed cutoff for new effects.
    pub stop_generation: u64,
    /// Accepted objective: the span of the person's message that started the task.
    #[serde(borrow)]
    pub objective: Cow<'a, str>,
    /// Digest of the frozen objective and completion questions.
    #[serde(borrow)]
    pub goal_digest: Cow<'a, str>,
    /// The task's completion statements, as named questions with both criteria.
    pub questions: Vec<crate::decision::NamedQuestion>,
    /// Current durable state.
    pub state: DurableTaskState,
    /// Inputs whose meaning is included in the supplied state.
    pub covered_input_sequence: u64,
    /// Last accepted input; recovery must incorporate any gap before new effects.
    pub input_sequence: u64,
    /// Native ordinal offered for the next immutable publication identity.
    pub effect_cursor: u64,
    /// Last confirmed effect covered by the saved state.
    pub confirmed_effect_watermark: u64,
    /// Compatible complete checkpoint, if one has been published.
    #[serde(borrow)]
    pub checkpoint_id: Option<Cow<'a, str>>,
    /// Last complete saved generation, distinct from allocated failed plans.
    pub checkpoint_generation: Option<u64>,
    /// Commit the saved checkpoint was captured at; absent for API-only or unsaved tasks.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_commit_oid: Option<Cow<'a, str>>,
    /// Existing wall deadline; waking does not extend it.
    #[serde(with = "crate::instant")]
    pub expires_at: jiff::Timestamp,
    /// Cumulative bounds, clamped by existing fleet/credit ceilings.
    pub limits: DurableTaskLimits,
    /// Already consumed and reserved work.
    pub usage: DurableTaskUsage,
}

impl DurableTaskContext<'_> {
    /// Detach a decoded control response before dropping its HTTP body.
    #[must_use]
    pub fn into_owned(self) -> DurableTaskContext<'static> {
        DurableTaskContext {
            durable_task_id: Cow::Owned(self.durable_task_id.into_owned()),
            title: Cow::Owned(self.title.into_owned()),
            originating_item_id: Cow::Owned(self.originating_item_id.into_owned()),
            target: self.target,
            generation: self.generation,
            stop_generation: self.stop_generation,
            objective: Cow::Owned(self.objective.into_owned()),
            goal_digest: Cow::Owned(self.goal_digest.into_owned()),
            questions: self.questions,
            state: self.state,
            covered_input_sequence: self.covered_input_sequence,
            input_sequence: self.input_sequence,
            effect_cursor: self.effect_cursor,
            confirmed_effect_watermark: self.confirmed_effect_watermark,
            checkpoint_id: self.checkpoint_id.map(|id| Cow::Owned(id.into_owned())),
            checkpoint_generation: self.checkpoint_generation,
            checkpoint_commit_oid: self
                .checkpoint_commit_oid
                .map(|oid| Cow::Owned(oid.into_owned())),
            expires_at: self.expires_at,
            limits: self.limits,
            usage: self.usage,
        }
    }

    /// When a saved checkpoint's commit differs from the bound pull request's
    /// current head, returns the live head commit OID.
    #[must_use]
    pub fn moved_head(&self) -> Option<&str> {
        self.checkpoint_id.as_ref()?;
        let super::DurableTaskTarget::ExistingPr { head, .. } = &self.target else {
            return None;
        };
        let saved = self.checkpoint_commit_oid.as_deref()?;
        (saved != head.as_str()).then_some(head.as_str())
    }
}
