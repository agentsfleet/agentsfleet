//! What a runner said happened, in the shape the terminal row needs.
//!
//! Split from [`super::finalize`] on the seam between deciding and writing: this
//! file turns three loosely-related wire fields into one value that cannot
//! contradict itself, and the module next door writes rows from it.
//!
//! # The trust boundary is structural, not checked
//!
//! `ReportRequest` carries an [`Outcome`], an `Option<FailureClass>` and a
//! detail string as three INDEPENDENT fields, so the wire permits a `processed`
//! run that also names a `timeout_kill` and explains itself. A runner cannot be
//! trusted not to send one — and validating it would mean a check every reader
//! has to remember to perform.
//!
//! [`Verdict`] removes the possibility instead. `Succeeded` has nowhere to put
//! a cause, so the contradiction is not rejected at a boundary; it cannot be
//! constructed at all, and every consumer downstream gets the guarantee for
//! free.

use af_wire::report::{FailureClass, Outcome};

/// The runner's verdict, in the shape the terminal row needs.
///
/// An enum where the wire carries an [`Outcome`] beside an
/// `Option<FailureClass>` and a detail string that are only meaningful on one
/// of them. The conversion is where the trust boundary becomes structural: a
/// cause cannot accompany a clean run, because [`Verdict::Succeeded`] has
/// nowhere to put one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict<'a> {
    /// The run finished and produced a result.
    Succeeded,
    /// The run failed, with the cause the classification site knew.
    Failed {
        /// The classified cause, when the runner classified one.
        class: Option<FailureClass>,
        /// The human-readable cause. Empty when none was given.
        detail: &'a str,
    },
    /// A person stopped the run's turn. The run is billed; its turns get no
    /// answer and stay cancelled.
    Stopped,
    /// The run asked the person a question: the turn settles `waiting`, its
    /// answer is the question, and a `question` gate waits on the person.
    Waiting,
    /// The run armed a durable timer and yielded the turn: the turn settles
    /// `sleeping`, releasing the runner slot immediately until the timer fires
    /// or an early-cancel message wakes the fleet.
    Sleeping,
}

impl<'a> Verdict<'a> {
    /// The verdict a report carries.
    ///
    /// `report_mapping.fromReport`'s job, and the reason it is a conversion
    /// rather than three fields read separately: the wire permits a
    /// `processed` outcome alongside a populated `failure_reason`, and this is
    /// the one place that decides such a report is a clean run. A runner
    /// cannot contradict itself into a row that says both.
    #[must_use]
    pub const fn of(outcome: Outcome, class: Option<FailureClass>, detail: &'a str) -> Self {
        match outcome {
            Outcome::Processed => Self::Succeeded,
            Outcome::FleetError => Self::Failed { class, detail },
            Outcome::Stopped => Self::Stopped,
            Outcome::Waiting => Self::Waiting,
            Outcome::Sleeping => Self::Sleeping,
        }
    }

    /// Whether the run finished cleanly, which its runner counts as succeeded.
    #[must_use]
    pub const fn succeeded(self) -> bool {
        matches!(self, Self::Succeeded)
    }

    /// Whether the run failed, which owes a person who asked the failure
    /// notice when it wrote no answer. A stopped run owes nothing: the person
    /// who stopped it is the one who asked.
    #[must_use]
    pub const fn failed(self) -> bool {
        matches!(self, Self::Failed { .. })
    }

    /// Whether a person stopped the run, so the run row settles `stopped`.
    #[must_use]
    pub const fn stopped(self) -> bool {
        matches!(self, Self::Stopped)
    }

    /// Whether the run ended asking the person a question.
    #[must_use]
    pub const fn waiting(self) -> bool {
        matches!(self, Self::Waiting)
    }

    /// Whether the run yielded to sleep on an armed timer.
    #[must_use]
    pub const fn sleeping(self) -> bool {
        matches!(self, Self::Sleeping)
    }

    /// The status the event's terminal row takes.
    pub(super) const fn status(self) -> &'static str {
        match self {
            Self::Succeeded => af_core::turn::status::PROCESSED,
            Self::Failed { .. } => af_core::turn::status::FLEET_ERROR,
            Self::Stopped => af_core::turn::status::CANCELLED,
            Self::Waiting => af_core::turn::status::WAITING,
            Self::Sleeping => af_core::turn::status::SLEEPING,
        }
    }

    /// The stored `failure_label`, which a clean run has none of.
    ///
    /// The wire enum's own `snake_case` serde spelling, so a stored class
    /// reads the same as the reported one and a new class is spelled the
    /// moment it is declared.
    pub(super) fn label(self) -> Option<String> {
        match self {
            Self::Succeeded
            | Self::Stopped
            | Self::Waiting
            | Self::Sleeping
            | Self::Failed { class: None, .. } => None,
            Self::Failed {
                class: Some(class), ..
            } => af_core::spelling::to_spelling(&class),
        }
    }

    /// The stored `failure_detail`, which a clean run has none of.
    pub(super) fn detail(self) -> Option<&'a str> {
        match self {
            // A clean run has no cause, and a failure that named none stores
            // NULL rather than an empty string — so a consumer testing
            // `IS NULL` cannot be fooled by a runner that sent `""`.
            Self::Succeeded
            | Self::Stopped
            | Self::Waiting
            | Self::Sleeping
            | Self::Failed { detail: "", .. } => None,
            Self::Failed { detail, .. } => Some(detail),
        }
    }
}

/// What the terminal row records about a finished run.
///
/// A struct rather than four more parameters on `Runs::mark_terminal`,
/// which would take eight. Two of them are same-typed `i64` measurements a
/// transposition would compile straight through and store as each other — the
/// same hazard [`crate::run::sql::run::RunRow`] groups its binds against.
#[derive(Debug, Clone, Copy)]
pub struct Terminal<'a> {
    /// Whether the run finished, and why it did not.
    pub verdict: Verdict<'a>,
    /// The run's output, stored on both arms: a failure's CAUSE lives in
    /// `failure_detail`, and duplicating it here is how a consumer rendering
    /// the answer shows an error message as though the fleet had said it.
    pub response_text: &'a str,
    /// The run's total tokens, for reporting rather than billing.
    pub tokens: i64,
    /// Wall-clock milliseconds the run took.
    pub wall_ms: i64,
    /// The run's tool trace as the row stores it, call ids fenced; `None`
    /// when the runner sent none or it was dropped.
    pub tool_calls: Option<&'a str>,
}

#[cfg(test)]
mod tests;
