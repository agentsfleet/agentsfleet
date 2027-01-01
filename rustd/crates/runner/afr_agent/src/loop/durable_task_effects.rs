//! Recovery reads original effect identities before any further action or judgment.

use super::Harness;
use crate::{Result, decision::unavailable};
use af_wire::durable_task::{
    DurableTaskEffect, DurableTaskEffectState, DurableTaskEffectsQuery, DurableTaskInputsQuery,
};

impl Harness<'_, '_> {
    /// Reads what became of every publication the run has not settled yet,
    /// then the task again. Answers whether the task has an input, sent
    /// meanwhile, that the run has not taken yet.
    pub(super) async fn reconcile_durable_task_effects(&mut self) -> Result<bool> {
        let prepared = self.task.as_mut().ok_or_else(unavailable)?;
        let durable_task_id = prepared
            .inputs
            .current_durable_task
            .as_ref()
            .ok_or_else(unavailable)?
            .durable_task_id
            .to_string();
        let verbs = self.shared.run.verbs;
        // The commit of the last publication this walk saw confirmed.
        let mut own_head = None;
        // The walk reads every publication after the reconciled ordinal,
        // refused attempts as well as confirmations and uncertainties. A page
        // that promises more must advance that ordinal: one that advances
        // nothing disagrees with itself, and walking it again would spin.
        loop {
            if self.stop.is_cancelled() {
                return Err(unavailable());
            }
            let page_start = self.reconciled_effect_ordinal;
            let page = verbs
                .durable_task_effects(DurableTaskEffectsQuery {
                    fencing_token: self.shared.fencing_token,
                    durable_task_id: durable_task_id.clone(),
                    ordinal_after: self.reconciled_effect_ordinal,
                    starting_after: None,
                    limit: 50,
                })
                .await
                .map_err(crate::decision::native)?;
            for previous in page.effects {
                if let Some(commit) = self.apply_reconciled_effect(verbs, previous).await? {
                    own_head = Some(commit);
                }
            }
            if page.next_cursor.is_none() {
                break;
            }
            if self.reconciled_effect_ordinal == page_start {
                return Err(unavailable());
            }
        }
        self.read_reconciled(&durable_task_id, own_head.as_deref())
            .await
    }

    async fn apply_reconciled_effect(
        &mut self,
        verbs: &dyn afr_tools::RunVerbs,
        previous: DurableTaskEffect,
    ) -> Result<Option<String>> {
        if previous.ordinal
            != self
                .reconciled_effect_ordinal
                .checked_add(1)
                .ok_or_else(unavailable)?
        {
            return Err(unavailable());
        }
        let effect = reread_unsettled(verbs, previous).await?;
        if blocks_publication(effect.state, effect.commit.is_some()) {
            return Err(crate::error::ErrorKind::PublicationUnconfirmed.into());
        }
        if matches!(effect.state, DurableTaskEffectState::Confirmed) {
            self.confirmed_effect_watermark = effect.ordinal;
            self.unmet_streak.reset();
        }
        self.transcript.push(guffbolt::Message::user(
            self.shared
                .scrub
                .clean(serde_json::json!({ "native_publication_receipt": effect }).to_string())
                .into_inner(),
        ));
        self.reconciled_effect_ordinal = effect.ordinal;
        Ok(matches!(effect.state, DurableTaskEffectState::Confirmed)
            .then_some(effect.commit)
            .flatten())
    }

    /// Reads the task again after the walk and keeps the read only when its
    /// cursors are the ones the walk reached. `own_head` is the commit of the
    /// last publication the walk saw confirmed. A newer input is no
    /// disagreement: a person may send one between any two reads.
    async fn read_reconciled(
        &mut self,
        durable_task_id: &str,
        own_head: Option<&str>,
    ) -> Result<bool> {
        let prepared = self.task.as_mut().ok_or_else(unavailable)?;
        let mut inputs = self
            .shared
            .run
            .verbs
            .durable_task_inputs(DurableTaskInputsQuery {
                fencing_token: self.shared.fencing_token,
                starting_after: None,
                after_input_sequence: Some(self.incorporated_input_sequence),
                limit: 4,
            })
            .await
            .map_err(crate::decision::native)?;
        let current = inputs
            .current_durable_task
            .as_mut()
            .ok_or_else(unavailable)?;
        if current.durable_task_id != durable_task_id
            || current.confirmed_effect_watermark != self.confirmed_effect_watermark
            || current.effect_cursor != self.reconciled_effect_ordinal
            || current.covered_input_sequence != self.incorporated_input_sequence
            || current.input_sequence < self.incorporated_input_sequence
        {
            return Err(unavailable());
        }
        let newer_input = current.input_sequence > self.incorporated_input_sequence;
        // A head this walk did not confirm is another writer's: a refusal
        // moved the task to it after the read before this one.
        let off_head = super::durable_task::changed_head(
            prepared.inputs.current_durable_task.as_ref(),
            Some(current),
        )
        .is_some_and(|now| own_head != Some(now));
        super::durable_task_inputs::preserve_committed_checkpoint(
            prepared.inputs.current_durable_task.as_ref(),
            inputs.current_durable_task.as_mut(),
        );
        prepared.execution_deadline = inputs.execution_deadline;
        prepared.inputs = inputs;
        if off_head {
            self.off_head = true;
            return Err(unavailable());
        }
        Ok(newer_input)
    }
}

/// Reads back an effect whose outcome the page left unsettled, refusing one
/// whose identity, ordinal or tested content moved.
async fn reread_unsettled(
    verbs: &dyn afr_tools::RunVerbs,
    previous: DurableTaskEffect,
) -> Result<DurableTaskEffect> {
    if !matches!(
        previous.state,
        DurableTaskEffectState::Prepared
            | DurableTaskEffectState::Issued
            | DurableTaskEffectState::Unknown
    ) {
        return Ok(previous);
    }
    let recovered = verbs
        .durable_task_effect(&previous.effect_id)
        .await
        .map_err(crate::decision::native)?;
    if recovered.effect_id != previous.effect_id
        || recovered.ordinal != previous.ordinal
        || recovered.expected_head != previous.expected_head
        || recovered.tested_tree != previous.tested_tree
    {
        return Err(unavailable());
    }
    Ok(recovered)
}

/// Whether an effect in `state` blocks further publication: anything but a
/// confirmation with its commit or a refusal without one. An unknown remote
/// outcome cannot become a fresh operation after replacement.
const fn blocks_publication(state: DurableTaskEffectState, committed: bool) -> bool {
    match state {
        DurableTaskEffectState::Confirmed => !committed,
        DurableTaskEffectState::Refused => committed,
        DurableTaskEffectState::Prepared
        | DurableTaskEffectState::Issued
        | DurableTaskEffectState::Unknown => true,
    }
}
