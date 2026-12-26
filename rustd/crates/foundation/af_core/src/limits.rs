//! Bounded numbers policy is expressed in, with their clamps.
//!
//! A host's own memory and disk decide how many runs it takes at once: the
//! runner offers no more than its engine admits, whatever count it is given.
//! The clamp is applied on BOTH sides — the control plane at assignment, the
//! host at apply — which only works if both sides read the same numbers, so
//! they get a type rather than a pair of loose constants.

use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorKind, Result};

/// Workers a runner starts when the control plane assigns nothing else.
// limit: RN09
pub const DEFAULT_WORKERS: u32 = 1;

/// Fewest workers an assignment may carry; below this a runner does no work.
pub const MIN_WORKERS: u32 = 1;

/// Most workers an assignment may carry: the `INTEGER` column that stores it.
// limit: EX06
pub const MAX_WORKERS: u32 = i32::MAX.cast_unsigned();

/// Most runs one turn is issued before the daemon ends it as failed, when the
/// deployment's `[turns] max_runs_per_turn` names no other number.
///
/// A run that lapses is reassigned and its turn runs again from the start.
/// A turn that outlived this many holders will not finish on another one,
/// and while it heads its fleet's queue nothing behind it runs. A durable
/// task's turn is bounded by the task's own run allowance instead.
// limit: CH10
pub const DEFAULT_MAX_RUNS_PER_TURN: u32 = 3;

/// How many workers a runner is assigned, guaranteed within `MIN..=MAX`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct WorkerCount(u32);

impl WorkerCount {
    /// Builds a worker count, rejecting a value outside `MIN_WORKERS..=MAX_WORKERS`.
    ///
    /// Use this where a caller can be told it is wrong — an operator-facing
    /// form, a configuration read. On the assignment path use
    /// [`WorkerCount::clamping`]: a runner is enrolled with a corrected count
    /// rather than refused.
    ///
    /// # Errors
    /// Returns an out-of-range error naming the bound and the offending value.
    pub fn new(workers: u32) -> Result<Self> {
        if (MIN_WORKERS..=MAX_WORKERS).contains(&workers) {
            Ok(Self(workers))
        } else {
            Err(Error::from(ErrorKind::OutOfRange {
                name: "worker_count",
                value: workers,
                min: MIN_WORKERS,
                max: MAX_WORKERS,
            }))
        }
    }

    /// Builds a worker count by clamping into range, never failing.
    ///
    /// This is the assignment-path behaviour: `RegisterResponse` echoes the
    /// assignment "as stored (`worker_count` clamped into the shared bounds)", so
    /// an out-of-range request is corrected and reflected back rather than
    /// refused. Rejecting here instead would be a behaviour change wearing a
    /// stricter type.
    #[must_use]
    pub const fn clamping(workers: u32) -> Self {
        Self(if workers < MIN_WORKERS {
            MIN_WORKERS
        } else if workers > MAX_WORKERS {
            MAX_WORKERS
        } else {
            workers
        })
    }

    /// The count as a plain number.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl Default for WorkerCount {
    fn default() -> Self {
        Self(DEFAULT_WORKERS)
    }
}

impl<'de> Deserialize<'de> for WorkerCount {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Clamping, not rejecting: this is the wire path, and a stored or
        // transmitted value is corrected rather than the runner refused.
        Ok(Self::clamping(u32::deserialize(deserializer)?))
    }
}
