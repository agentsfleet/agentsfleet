//! Why a run ended before it finished: its report's detail, and the only words
//! a person gets about a task run that left no goal report.

use af_core::error_code;
use af_wire::durable_task::{DecisionReceipt, DecisionUnavailableCause};
use afr_tools::verbs::Unanswered;

use super::{Ending, Harness};
use crate::error::ErrorKind;

pub(super) const NO_GOAL_CHECK: &str =
    "the task's goal check could not run, because no decision model is assigned to this run";
pub(super) const SUMMARY_CUT: &str = "the task's goal check could not run, because the summary of this run's work was cut off before it finished";
pub(super) const EVIDENCE_UNAVAILABLE: &str =
    "the task's goal check could not run, because this run's work could not be summarised for it";
pub(super) const OUT_OF_CREDIT: &str = "the task's goal check could not run, because the workspace is out of credit (add credit first)";
pub(super) const GOAL_LATE: &str =
    "we could not check whether the goal is met, because the check did not answer in time";
pub(super) const GOAL_KEY_REFUSED: &str = "we could not check whether the goal is met, because the check's model provider refused its key";
pub(super) const GOAL_RATE_LIMITED: &str = "we could not check whether the goal is met, because the check's model provider rate-limited the request";
pub(super) const GOAL_PROVIDER_ERROR: &str = "we could not check whether the goal is met, because the check's model provider returned a server error";
pub(super) const GOAL_REQUEST_REFUSED: &str = "we could not check whether the goal is met, because the check's model provider refused the request";
pub(super) const GOAL_NO_KEY: &str = "we could not check whether the goal is met, because no key is set for the check's model provider";
pub(super) const GOAL_NOT_MADE: &str =
    "we could not check whether the goal is met, because the check could not be made";
pub(super) const GOAL_UNREADABLE: &str = "we could not check whether the goal is met, because the check sent an answer we could not read";
pub(super) const TASK_UNREADABLE: &str = "the task's new input or saved changes could not be read";
pub(super) const CHANGE_UNCONFIRMED: &str =
    "GitHub has not confirmed the task's last change to its pull request yet";
pub(super) const SUMMARY_LATE: &str = "the task's goal check could not run, because the summary of this run's work was not ready in time";
pub(super) const HEAD_MOVED: &str = "the pull request changed while the run was working on it";
pub(super) const REPLIES_UNSETTLED: &str =
    "the run could not confirm that it had read the latest message to the task";
pub(super) const HISTORY_UNSAVED: &str = "the task's private history could not be saved";
pub(super) const SAVE_UNCONFIRMED: &str = "the run's saved progress could not be confirmed";
pub(super) const REPLY_CUT: &str = "the model's reply was cut off before it finished";
pub(super) const TIME_SPENT: &str = "the run used all of its time before it finished";

impl Harness<'_, '_> {
    /// Ends the run stopped, keeping `why` for its report. A stop from outside
    /// interrupts the same work, so it names no cause of its own here.
    pub(super) fn stopped(&mut self, why: &'static str) -> Ending {
        self.stops_for(why);
        Ending::Stopped
    }

    /// Keeps `why` as this run's reason, unless a stop from outside ended it.
    /// A reason already kept stays: the stop came after it.
    pub(super) fn stops_for(&mut self, why: &'static str) {
        self.stopped_by = kept(self.stopped_by, self.stop.is_cancelled(), why);
    }

    /// Ends the run because its progress could not be saved, unless it had
    /// stopped for a reason of its own before, which a person needs first. The
    /// capture owner stops the run's token as it fails, so the token is no sign
    /// here of a stop from outside.
    pub(super) fn save_failed(&mut self) -> Ending {
        self.stopped_by.get_or_insert(SAVE_UNCONFIRMED);
        Ending::Stopped
    }

    /// Ends a run whose task could not be read past `failure`, naming what
    /// stood in the way: another writer, a change GitHub has not confirmed, the
    /// clock, or the read itself.
    pub(super) fn unread(&mut self, failure: &crate::Error) -> Ending {
        let reason = if self.off_head {
            HEAD_MOVED
        } else if matches!(failure.kind(), ErrorKind::PublicationUnconfirmed) {
            CHANGE_UNCONFIRMED
        } else if self.durable_task_execution_budget().is_none() {
            TIME_SPENT
        } else {
            TASK_UNREADABLE
        };
        if !self.stop.is_cancelled() {
            let (event, error_code) = ("task_state_unreadable", failure.code().as_str());
            tracing::warn!(event, error_code, reason);
        }
        self.stopped(reason)
    }
}

/// What a person reads about a goal check that gave no judgment.
pub(super) fn unjudged(failure: &crate::Error) -> &'static str {
    match failure.kind() {
        ErrorKind::GoalUnreadable => GOAL_UNREADABLE,
        ErrorKind::GoalUnanswered { failure } => match failure {
            None
            | Some(DecisionReceipt::Unknown {
                cause: DecisionUnavailableCause::Timeout,
            }) => GOAL_LATE,
            Some(DecisionReceipt::Unknown {
                cause:
                    DecisionUnavailableCause::ProviderStatus {
                        status: 401 | 403, ..
                    },
            }) => GOAL_KEY_REFUSED,
            Some(DecisionReceipt::Unknown {
                cause:
                    DecisionUnavailableCause::ProviderStatus {
                        status: 429 | 529, ..
                    },
            }) => GOAL_RATE_LIMITED,
            Some(DecisionReceipt::Unknown {
                cause:
                    DecisionUnavailableCause::ProviderStatus {
                        status: 500..=599, ..
                    },
            }) => GOAL_PROVIDER_ERROR,
            Some(DecisionReceipt::Unknown {
                cause:
                    DecisionUnavailableCause::ProviderStatus {
                        status: 400..=499, ..
                    },
            }) => GOAL_REQUEST_REFUSED,
            Some(_made) => GOAL_NOT_MADE,
        },
        ErrorKind::DurableTaskNative {
            reason: Unanswered::Refused(Some(code)),
        } if *code == error_code::RUN_RENEWAL_NO_CREDITS => OUT_OF_CREDIT,
        ErrorKind::DurableTaskNative {
            reason: Unanswered::Refused(Some(code)),
        } if *code == error_code::PROVIDER_PLATFORM_KEY_MISSING => GOAL_NO_KEY,
        _not_made => GOAL_NOT_MADE,
    }
}

/// The reason a run keeps once `why` arrives. A stop from outside names no
/// cause, so what was kept before it stays.
const fn kept(
    before: Option<&'static str>,
    stopped_outside: bool,
    why: &'static str,
) -> Option<&'static str> {
    if stopped_outside { before } else { Some(why) }
}

#[cfg(test)]
#[path = "stopped_tests.rs"]
mod tests;
