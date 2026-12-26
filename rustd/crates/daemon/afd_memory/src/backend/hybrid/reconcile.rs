//! What a turn may change: the facts put before the extraction model, and the
//! writes its answer asks for.

use super::openai::{ExistingFact, ReconcileAction};
use super::store::PreparedMutation;
use crate::backend::ScrubbedTurn;

/// The most of a turn the related-fact search is made from: the provider reads
/// 8,192 tokens of one text (`text-embedding-3-small`), and a token is never
/// less than one byte.
// limit: ME05
pub(super) const TURN_QUERY_MAX_BYTES: usize = 8_192;

pub(super) fn turn_query_text(turn: &ScrubbedTurn) -> String {
    let mut combined = String::new();
    let user = turn.user_message().trim();
    let assistant = turn.assistant_message().trim();
    if !user.is_empty() {
        combined.push_str(user);
    }
    if !assistant.is_empty() {
        if !combined.is_empty() {
            combined.push(' ');
        }
        combined.push_str(assistant);
    }
    combined.truncate(combined.floor_char_boundary(TURN_QUERY_MAX_BYTES));
    combined
}

pub(super) fn collect_texts(actions: &[ReconcileAction]) -> Vec<String> {
    actions
        .iter()
        .filter_map(|action| match action {
            ReconcileAction::Add { text } | ReconcileAction::Update { text, .. } => {
                Some(text.clone())
            }
            ReconcileAction::Delete { .. } => None,
        })
        .collect()
}

/// The writes `actions` ask for, from a turn settled at the given time and
/// shared or not. A fact a later turn wrote is left as it is.
pub(super) fn prepare_mutations(
    existing: &[ExistingFact],
    actions: Vec<ReconcileAction>,
    embeddings: Vec<String>,
    turn: (jiff::Timestamp, bool),
) -> Vec<PreparedMutation> {
    let (settled_at, shared) = turn;
    let may_change = |index: usize| {
        existing
            .get(index)
            .filter(|fact| !fact.outdates(settled_at))
    };
    let mut embed_iter = embeddings.into_iter();
    let mut out = Vec::with_capacity(actions.len());
    for action in actions {
        match action {
            ReconcileAction::Add { text } => {
                if let Some(embedding) = embed_iter.next() {
                    out.push(PreparedMutation::Insert {
                        content: text,
                        embedding,
                        shared,
                    });
                }
            }
            ReconcileAction::Update { index, text } => {
                let embedding = embed_iter.next();
                if let (Some(fact), Some(embedding)) = (may_change(index), embedding) {
                    out.push(PreparedMutation::Update {
                        id: fact.id.clone(),
                        content: text,
                        embedding,
                        shared,
                    });
                }
            }
            ReconcileAction::Delete { index } => {
                if let Some(fact) = may_change(index) {
                    out.push(PreparedMutation::Delete {
                        id: fact.id.clone(),
                    });
                }
            }
        }
    }
    out
}
