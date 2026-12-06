//! Semantic identity excludes worker ownership and changing accounting counters.

use af_core::id::Uuid7;
use af_wire::durable_task::{DecisionAssessment, DurableTaskContext};
use serde::{Deserialize, Serialize};

use crate::{
    Result,
    durable_task::{DurableTaskRefusal, guard},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub(super) struct DurableTaskStamp {
    pub durable_task_id: Uuid7,
    #[sqlx(try_from = "i64")]
    pub generation: u64,
    #[sqlx(try_from = "i64")]
    pub stop_generation: u64,
    pub goal_digest: String,
    pub state: String,
    #[sqlx(try_from = "i64")]
    pub covered_input_sequence: u64,
    #[sqlx(try_from = "i64")]
    pub effect_cursor: u64,
    #[sqlx(try_from = "i64")]
    pub confirmed_effect_watermark: u64,
}

impl DurableTaskStamp {
    /// The stamp `task` carries, or `None` when its identifiers are not
    /// `UUIDv7s` and so can match no stored stamp.
    pub(super) fn of(task: &DurableTaskContext<'_>) -> Option<Self> {
        Some(Self {
            durable_task_id: Uuid7::parse(&task.durable_task_id).ok()?,
            generation: task.generation,
            stop_generation: task.stop_generation,
            goal_digest: task.goal_digest.to_string(),
            state: task.state.as_str().to_owned(),
            covered_input_sequence: task.covered_input_sequence,
            effect_cursor: task.effect_cursor,
            confirmed_effect_watermark: task.confirmed_effect_watermark,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AssessedContext {
    pub source_turn_id: Uuid7,
    pub assessment: DecisionAssessment,
    pub profile_revision_id: Uuid7,
    pub questions_digest: String,
    pub execution: Option<DurableTaskStamp>,
}

#[derive(Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
enum Subject<'a> {
    Goal { action_group_id: &'a str },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SubjectId {
    pub durable_task_id: Uuid7,
    pub durable_task_generation: i64,
    pub action_group_id: Uuid7,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AssessmentKey {
    pub durable_task_id: Uuid7,
    pub durable_task_generation: i64,
    pub action_group_id: Uuid7,
    pub context_digest: String,
}

impl AssessedContext {
    pub(super) fn key(&self) -> Result<AssessmentKey> {
        let DecisionAssessment::Goal { action_group_id } = &self.assessment;
        let subject_id = subject_id(
            &self.assessment,
            self.execution
                .as_ref()
                .map(|task| (&task.durable_task_id, task.generation)),
        )?;
        let subject = Subject::Goal { action_group_id };
        let bytes = serde_json::to_vec(&(
            subject,
            &self.profile_revision_id,
            &self.questions_digest,
            &self.execution,
        ))
        .map_err(af_core::json::Unreadable::from)?;
        Ok(AssessmentKey {
            durable_task_id: subject_id.durable_task_id,
            durable_task_generation: subject_id.durable_task_generation,
            action_group_id: subject_id.action_group_id,
            context_digest: af_core::etag::sha256_hex(&bytes),
        })
    }
}

pub(super) fn subject_id(
    assessment: &DecisionAssessment,
    task: Option<(&Uuid7, u64)>,
) -> Result<SubjectId> {
    let DecisionAssessment::Goal { action_group_id } = assessment;
    let (task_id, generation) = task.ok_or(DurableTaskRefusal::InvalidTarget)?;
    let durable_task_generation =
        i64::try_from(generation).map_err(|_range| DurableTaskRefusal::InvalidTarget)?;
    Ok(SubjectId {
        durable_task_id: task_id.clone(),
        durable_task_generation,
        action_group_id: guard::wire(action_group_id)?,
    })
}
