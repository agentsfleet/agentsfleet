//! Assembles recovered accepted meanings and original reply receipts from the
//! folded chat-run input read.

use std::collections::BTreeMap;

use af_core::id::Uuid7;
use af_wire::durable_task::{
    DurableTaskAcceptedInterpretation, DurableTaskItemBinding, DurableTaskRecoveredItem,
};

use crate::{Result, durable_task::row};

pub(super) struct InterpretationRow {
    pub(super) source_turn_id: Uuid7,
    pub(super) source_producer: String,
    pub(super) source_request_json: String,
    pub(super) item_id: Uuid7,
    pub(super) durable_task_id: Uuid7,
    pub(super) generation: Option<i64>,
    pub(super) input_sequence: Option<i64>,
    pub(super) action: String,
    pub(super) accepted_text: String,
    pub(super) interpretation: String,
    pub(super) response_text: Option<String>,
}

pub(super) fn assemble(
    rows: Vec<InterpretationRow>,
) -> Result<BTreeMap<Uuid7, DurableTaskAcceptedInterpretation>> {
    let mut interpretations: BTreeMap<Uuid7, DurableTaskAcceptedInterpretation> = BTreeMap::new();
    for item in rows {
        let message = crate::durable_task::accept::source::message_for(
            &item.source_producer,
            &item.source_request_json,
        )?;
        let action = row::action(&item.action)?;
        let binding = DurableTaskItemBinding {
            item_id: item.item_id.into(),
            durable_task_generation: row::optional_counter(item.generation, "generation")?,
            // Chat-run input reads own no current durable task, so no item applies here.
            applies_here: false,
            durable_task_id: Some(item.durable_task_id.into()),
            action,
            input_sequence: row::optional_counter(item.input_sequence, "input sequence")?,
        };
        let accepted = interpretations
            .entry(item.source_turn_id.clone())
            .or_insert_with(|| DurableTaskAcceptedInterpretation {
                source_turn_id: item.source_turn_id.into(),
                message: message.into_owned(),
                items: Vec::new(),
            });
        accepted.items.push(DurableTaskRecoveredItem {
            binding,
            accepted_text: item.accepted_text,
            interpretation: item.interpretation,
            response_text: item.response_text,
        });
    }
    Ok(interpretations)
}
