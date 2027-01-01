//! The agent loop: turns until the model answers without a tool call, the
//! context cap is reached, the run is stopped, or the provider fails.
//!
//! Each lane (`chat`, `task`, or cross-turn `subagent`) runs its own independent
//! [`Harness`] loop against its own sandbox and `loops.threads` transcript.
//! `guffbolt` makes each model call, runs and ends each tool call, and keeps
//! the transcript; cross-turn async subagent calls go through fenced daemon verbs.
//! `docs/architecture/runner_execution.md` §"Tool catalog" is the design.

use afr_tools::Selection;
use guffbolt::Transcript;
use tokio_util::sync::CancellationToken;

pub use self::entry::Loop;
pub use self::shared::RunLimits;
use self::shared::Shared;
use crate::context::Checkpoints;
use crate::events::Live;
use crate::router::Router;

const EVENT_CHECKPOINT_FAILED: &str = "memory_checkpoint_failed";
const EVENT_TURN_STARTED: &str = "provider_turn_started";
const EVENT_TURN_COMPLETED: &str = "provider_turn_completed";
const EVENT_PROVIDER_FAILED: &str = "provider_turn_failed";
/// Why a turn the run stopped did not complete.
const REASON_STOPPED: &str = "run_stopped";

/// How a loop's turns ended, a failure being the provider's.
pub(crate) type Ending = guffbolt::Ending<af_providers::Error>;

/// One loop in progress: the root, or a child.
pub(crate) struct Harness<'s, 'run> {
    task: Option<crate::PreparedDurableTask>,
    incorporated_input_sequence: u64,
    reconciled_effect_ordinal: u64,
    confirmed_effect_watermark: u64,
    /// Whether another writer moved the pull request head under this run. Its
    /// files no longer sit on the task's head, so its end saves nothing.
    off_head: bool,
    durable_task_report: Option<af_wire::durable_task::DurableTaskReport>,
    evidence_start: usize,
    /// Smallest raw evidence byte size already refused (locally or by daemon/provider);
    /// cumulative evidence only grows, so later checks >= this jump straight to summary.
    raw_refused_min_bytes: Option<usize>,
    unmet_streak: durable_task::UnmetStreak,
    /// Why this run ends, should its time end now: its work, or the goal check
    /// it waits for.
    out_of_time: &'static str,
    /// What ended this run before it finished, in the words its report
    /// carries; none when it was stopped from outside.
    stopped_by: Option<&'static str>,
    pub(crate) shared: &'s Shared<'run>,
    /// Loop nesting depth (always 0 now that subagents run on independent lanes).
    pub(crate) depth: u8,
    /// Cancelled when this loop is to end: the run's token for the root, a
    /// descendant of its parent's for a child.
    pub(crate) stop: CancellationToken,
    /// The tools the run was offered; `guffbolt` narrows a child's.
    pub(crate) selection: &'s Selection<'run>,
    /// Every tool this loop holds, and how a call reaches one.
    router: Router<'s, 'run>,

    live: Live<'s>,
    checkpoints: Checkpoints,
    context: context::State,
    /// The conversation `guffbolt` keeps for this loop.
    transcript: Transcript,
    driver: guffbolt::DriveState,
    /// The last folded message this loop took, by sequence; 0 before the
    /// first. A child takes none.
    folded_through: i64,
    folded_inputs: Vec<crate::engine::FoldRef>,
    turn_checkpoint: Option<af_wire::run::TurnResume>,
    /// The last save, while it publishes after the run resumed.
    publication: Option<(crate::Publication, crate::engine::RecoveryWitness)>,
    /// The servers the run's end stopped; empty until then.
    stopped_daemons: Vec<crate::engine::StoppedDaemon>,
    /// Whether a save found no checkpoint storage: no later boundary saves.
    unconfigured: bool,
    /// Whether the daemon's assignment already answered this loop's next fold ask:
    /// its run said no later message waited, so the ask before the first
    /// model call would be assigned nothing. Spent by that ask.
    assignment_answered: bool,
}

impl Harness<'_, '_> {
    /// Runs the root's turns to their end, with a durable task's additions
    /// when it is one; `guffbolt` drives every child's.
    pub(crate) async fn drive(&mut self) -> Ending {
        if let Some(ending) = self.take_waiting_task_input().await {
            return ending;
        }
        let mut state = std::mem::take(&mut self.driver);
        let ending = if self.task.is_some() {
            let mut additions = durable_task::DurableTask::default();
            let ending = guffbolt::drive(self, &mut additions, &mut state).await;
            self.driver = state;
            if additions.reply_cut {
                self.stopped(stopped::REPLY_CUT)
            } else if additions.slice_overrun
                && matches!(ending, Ending::Stopped)
                && self.driver.waiting().is_none()
                && !self.stop.is_cancelled()
            {
                if let Some(report) = self.slice_yield_report() {
                    self.durable_task_report = Some(report);
                    let said = durable_task::last_assistant_answer(&self.transcript);
                    Ending::Answered(durable_task::reply(
                        af_wire::decision::GoalNext::Continue,
                        &said,
                    ))
                } else {
                    self.stopped(stopped::TIME_SPENT)
                }
            } else if matches!(ending, Ending::Stopped)
                && self.stopped_by.is_none()
                && self.durable_task_execution_budget().is_none()
            {
                // No time was left when the loop began, so no step ran.
                self.stopped(stopped::TIME_SPENT)
            } else {
                ending
            }
        } else {
            let ending = guffbolt::drive(self, &mut recovery_boundary::Root, &mut state).await;
            self.driver = state;
            ending
        };
        self.settle_question(ending)
    }
}

mod construction;
mod context;
mod conversation;
pub(crate) mod durable_task;
mod durable_task_effects;
mod durable_task_evidence;
mod durable_task_evidence_codec;
mod durable_task_inputs;
mod durable_task_replies;
mod durable_task_slice;
mod entry;
mod finish;
mod observe;
mod publication;
mod recovery_boundary;
mod recovery_notes;
mod recovery_receipt;
pub(crate) mod shared;
mod stopped;
mod summary;
mod task_source;
mod uploads;

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod durable_task_tests;

#[cfg(test)]
mod image_tests;

#[cfg(test)]
mod budget_tests;

#[cfg(test)]
mod history_tests;

#[cfg(test)]
mod task_source_tests;

#[cfg(test)]
mod guidance_tests;

#[cfg(test)]
mod provider_failure_tests;

#[cfg(test)]
mod turn_tests;

#[cfg(test)]
mod secret_tests;

#[cfg(test)]
mod end_tests;

#[cfg(test)]
mod memory_round_trip_tests;
#[cfg(test)]
mod memory_tests;

#[cfg(test)]
mod session_tests;

#[cfg(test)]
mod conversation_edges_tests;

#[cfg(test)]
mod checkout_tests;

#[cfg(test)]
mod compaction_tests;

#[cfg(test)]
mod fold_tests;

#[cfg(test)]
mod quiet_tests;

#[cfg(test)]
mod saved_tests;

#[cfg(test)]
mod recovery_boundary_tests;

#[cfg(test)]
mod publication_wait_tests;

#[cfg(test)]
mod save_policy_tests;

#[cfg(test)]
mod finished_tests;

#[cfg(test)]
mod answer_tests;

#[cfg(test)]
mod mcp_tests;

#[cfg(test)]
mod uploads_tests;
