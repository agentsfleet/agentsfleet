//! Push-woken fold assignment for one held run.
//!
//! Intermediate steps skip the daemon round trip unless a `FoldWaits` frame
//! (or assignment/reconnect signal) marked waiting input for this run. The
//! post-answer backstop always asks the daemon once so no input is missed.

use super::FencedVerbs;

#[async_trait::async_trait]
impl afr_agent::Inbox for FencedVerbs<'_> {
    async fn assign(&self, after_sequence: i64) -> Vec<afr_agent::Folded> {
        if !self.plane.stream.running.take_fold_waits(self.run_id) {
            return Vec::new();
        }
        self.fetch_folds(after_sequence).await
    }

    async fn assign_final(&self, after_sequence: i64) -> Vec<afr_agent::Folded> {
        let _ = self.plane.stream.running.take_fold_waits(self.run_id);
        self.fetch_folds(after_sequence).await
    }

    async fn wait_ready(&self) {
        self.plane
            .stream
            .running
            .wait_inbox_ready(self.run_id)
            .await;
    }
}

impl FencedVerbs<'_> {
    async fn fetch_folds(&self, after_sequence: i64) -> Vec<afr_agent::Folded> {
        // The loop drops this future when the run stops, so a stopped run's
        // last assignment leaves this record alone.
        let event = EVENT_FOLD_ASSIGNMENT_STARTED;
        tracing::debug!(after_sequence, event);
        let assigned: crate::Result<Vec<afr_agent::Folded>> = self
            .plane
            .folds(self.run_id, self.fencing_token, after_sequence)
            .await
            .and_then(|body| {
                body.decode::<af_wire::fold::FoldResponse<'_>>()
                    .map(|reply| {
                        reply
                            .inputs
                            .into_iter()
                            .map(|input| afr_agent::Folded {
                                turn_id: input.turn_id.into_owned(),
                                sequence: input.sequence,
                                text: input.text.into_owned(),
                            })
                            .collect()
                    })
            });
        match assigned {
            Ok(folded) => {
                let (count, event) = (folded.len(), EVENT_FOLD_ASSIGNMENT_COMPLETED);
                tracing::debug!(after_sequence, assigned = count, event);
                folded
            }
            Err(failure) => {
                // The next assignment asks from the same place, so nothing is lost.
                let error_code = failure.code().as_str();
                tracing::warn!(
                    event = EVENT_FOLD_ASSIGNMENT_FAILED,
                    error_code,
                    after_sequence
                );
                Vec::new()
            }
        }
    }
}

/// An assignment of the messages the fleet received while the run works was asked for.
const EVENT_FOLD_ASSIGNMENT_STARTED: &str = "fold_assignment_started";
/// An assignment was answered, with however many messages.
const EVENT_FOLD_ASSIGNMENT_COMPLETED: &str = "fold_assignment_completed";
/// An assignment went unanswered.
const EVENT_FOLD_ASSIGNMENT_FAILED: &str = "fold_assignment_failed";
