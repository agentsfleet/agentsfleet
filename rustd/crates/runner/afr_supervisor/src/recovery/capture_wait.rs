//! A capture waits for the repository base another task is still saving,
//! without holding the host's file slot while it does.

use super::Capture;
use crate::{Result, error};
use af_core::error_code;
use af_wire::durable_task::{CheckpointPlan, CheckpointPlanInput};

impl Capture<'_> {
    /// Plans `input`, waiting while another task's capture still saves the
    /// repository base this plan reuses. The daemon bounds the wait: it stops
    /// answering pending once that capture's run is gone or its transfer
    /// window ends. A refused plan commits no receipt, so each try sends the
    /// same operation. A pause ends early when the daemon says a base was
    /// saved, so the capture plans again at once; the pause itself is what a
    /// lost message costs. The file slot is given back for each pause and
    /// held again before the next plan, so a plan is only ever granted to a
    /// capture that can start its file work.
    ///
    /// The pauses are backon's, stepped here: its `Retryable` over a call
    /// borrowing this capture leaves the run loop's future unprovably `Send`.
    pub(super) async fn plan_once_base_is_saved(
        &self,
        input: &CheckpointPlanInput,
    ) -> Result<CheckpointPlan> {
        let durable_task_id = self.task.durable_task_id.as_ref();
        let started = tokio::time::Instant::now();
        let mut pauses = self.plane.runtime.endless();
        let mut polls = 0_u32;
        let mut woken = 0_u32;
        let ready = &self.plane.stream.running.bases_ready;
        let waiting = async {
            loop {
                // Registered before the plan is sent, so a base saved while
                // the answer is in flight still ends the pause that follows.
                let mut saved = std::pin::pin!(ready.notified());
                saved.as_mut().enable();
                let planned = self
                    .plane
                    .durable_task_checkpoint_plan(self.run, input)
                    .await;
                let Some(pause) = planned
                    .as_ref()
                    .err()
                    .filter(|failure| base_pending(failure))
                    .and_then(|_pending| pauses.next())
                else {
                    return planned;
                };
                polls = polls.saturating_add(1);
                let event = "checkpoint_base_pending_poll";
                let wait_ms = u64::try_from(pause.as_millis()).unwrap_or(u64::MAX);
                tracing::debug!(event, durable_task_id, wait_ms);
                if let Some(slot) = self.slot {
                    slot.release();
                }
                tokio::select! {
                    () = tokio::time::sleep(pause) => {}
                    () = saved => woken = woken.saturating_add(1),
                }
                if let Some(slot) = self.slot {
                    slot.retake().await?;
                }
            }
        };
        let planned = self.stop.run_until_cancelled(waiting).await;
        if polls > 0 {
            let event = "checkpoint_base_pending_wait";
            let outcome = match &planned {
                Some(Ok(_)) => "planned",
                Some(Err(_)) => "refused",
                None => "cancelled",
            };
            let waited_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            tracing::info!(event, durable_task_id, polls, woken, waited_ms, outcome);
        }
        planned.ok_or_else(|| error::config("checkpoint capture was cancelled"))?
    }
}

/// Whether a plan was refused only because its base is still being saved.
fn base_pending(failure: &crate::Error) -> bool {
    failure.refusal_code() == Some(error_code::DURABLE_TASK_BASE_PENDING)
}
