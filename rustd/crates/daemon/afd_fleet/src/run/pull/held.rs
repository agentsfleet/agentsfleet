//! The assignment a pass holds once it wins a fleet, and the one place it is let
//! go.
//!
//! Every ending that issues no run frees the assignment — a refusal, a retry, a
//! park, a fault — and it is freed here, after the pass has its answer, so a
//! stop added later cannot forget to. Each of those endings used to return
//! with the assignment still held, and the fleet's next event waited out the
//! assignment's whole lifetime behind an answer that had already been given.
//!
//! An assignment the issue refused for room, time or a moved placement choice
//! also rings its fleet's wake once freed, as a released unsent run does: the
//! scheduler runs no timer, so a turn nobody rings waits for whichever pass
//! reaches it next.

use std::time::Instant;

use af_core::id::Uuid7;
use af_observability::verb_span::{AssignStage, VerbClock};
use af_wire::run::RunPayload;
use jiff::Timestamp;

use super::RunService;
use super::step::{Assigned, Step};
use crate::error::Result;
use crate::run::AssignedRun;
use crate::run::affinity::Fence;
use crate::run::envelope::Acquired;
use crate::run::issue::Refused;

/// What a pass must let go of when it issues no run.
struct Held {
    lane_id: Uuid7,
    fleet_id: Uuid7,
    fence: Fence,
    turn_id: Uuid7,
    attempt_id: Uuid7,
    hold_reserved: bool,
}

impl Held {
    const fn thread_row_id(&self) -> &Uuid7 {
        &self.lane_id
    }
}

impl RunService {
    /// Runs an assigned pass, marking the start check, the issue and the assignment's
    /// encoding on `clock`. The issue ends where `emit` is called, or where the
    /// delivery returns without calling it, so a refused assignment shows `issue`
    /// and no `encode`.
    pub(super) async fn run_assigned_with<T, F>(
        &self,
        acquired: Acquired,
        runner_id: &Uuid7,
        now: Timestamp,
        began: Instant,
        clock: &mut VerbClock<AssignStage>,
        emit: &mut F,
    ) -> Result<Option<T>>
    where
        T: Send,
        F: for<'a> FnMut(RunPayload<'a>, AssignedRun) -> T + Send,
    {
        let attempt_id = self.runs.entropy().uuid7(now)?;
        let mut held = Held {
            lane_id: acquired.lane_id.clone(),
            fleet_id: acquired.fleet_id.clone(),
            fence: acquired.fence,
            turn_id: acquired.turn_id.clone(),
            attempt_id,
            hold_reserved: false,
        };
        clock.identify(held.turn_id.as_str(), held.fleet_id.as_str());
        let checked = self
            .check_assigned(acquired, &held.attempt_id, runner_id, now)
            .await;
        clock.mark(AssignStage::Admit);
        let pass = match checked.map(Step::proceed) {
            Ok(Ok(checked)) => {
                held.hold_reserved = true;
                let delivered = {
                    let mut timed = |run: RunPayload<'_>, assigned: AssignedRun| {
                        clock.mark(AssignStage::Issue);
                        let encoded = emit(run, assigned);
                        clock.mark(AssignStage::Encode);
                        encoded
                    };
                    self.deliver_with(runner_id, checked, now, began, &mut timed)
                        .await
                };
                // The issue ends where `emit` is called. When it never is (a
                // refusal or a fault), it ends here, so that attempt's time is
                // not left unexplained; a stage already marked keeps its first
                // reading.
                clock.mark(AssignStage::Issue);
                delivered
            }
            Ok(Err(ended)) => Ok(ended),
            Err(fault) => Err(fault),
        };
        match pass {
            Ok(Step::Go(Assigned(answer))) => Ok(Some(answer)),
            Ok(Step::Stop) => {
                self.let_go(&held).await;
                Ok(None)
            }
            Ok(Step::Lost(refused)) => {
                // The turn is still its fleet's head, and nothing else owes it
                // a pass: once freed, it is the next pass's hint. A full census
                // while the runner still offers a worker is a disagreement its
                // old runs' leases settle; a refused issue spends no credit, so
                // a ring would hand this runner the same pass again.
                let disputed = matches!(refused, Refused::CensusFull(_)) && self.runs.credits() > 0;
                if self.let_go(&held).await && !disputed {
                    afd_bus::wake::publish(&self.runs.streams(), held.fleet_id).await;
                }
                Ok(None)
            }
            Err(fault) => {
                self.let_go(&held).await;
                Err(fault)
            }
        }
    }

    /// Frees the assignment through the one best-effort release every
    /// run-less ending shares, and answers whether it did.
    async fn let_go(&self, held: &Held) -> bool {
        if held.hold_reserved
            && let Err(error) = self
                .biller
                .mark_attempt_settled(&held.attempt_id, false)
                .await
        {
            let reason = error.to_string();
            tracing::warn!(
                event = "billing_hold_release_failed",
                attempt_id = held.attempt_id.as_str(),
                reason
            );
        }
        self.runs.let_go(held.thread_row_id(), held.fence).await
    }
}

#[cfg(all(test, feature = "test-util"))]
#[path = "held_tests.rs"]
mod tests;
