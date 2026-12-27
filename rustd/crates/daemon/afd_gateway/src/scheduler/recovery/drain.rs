//! Give each credited connection one assignment at a time and bound concurrent ones.

use crate::{
    Gateway, Operation, Result,
    connection::{AssignMode, AssignOutcome, ConnectionHandle},
};
use futures_util::{StreamExt as _, stream::FuturesUnordered};
use std::{collections::VecDeque, sync::Arc};
use tokio_util::sync::CancellationToken;

/// Kept: with none a gated page ends the drain while recovery stays pending,
/// and unbounded pages can cycle the revisited prefix forever.
// limit: RN25
const EXTRA_PAGES_PER_HOST: usize = 4;

struct Host {
    connection: Arc<ConnectionHandle>,
    credits: usize,
    extra_pages: usize,
}

/// Outcome of advancing one host after a recovery assignment.
enum Step {
    /// Re-enqueue the host for another recovery assignment.
    Continue,
    /// The host drained cleanly, spent its credits, or errored.
    Done,
    /// The host hit [`EXTRA_PAGES_PER_HOST`] while work remained deferred.
    Yielded,
}

impl Host {
    fn new(connection: Arc<ConnectionHandle>) -> Self {
        let credits = connection.snapshot.lock().credits;
        Self {
            connection,
            credits,
            extra_pages: EXTRA_PAGES_PER_HOST,
        }
    }

    async fn assign(self) -> (Self, Result<AssignOutcome>) {
        let outcome = self.connection.assign(AssignMode::Recovery).await;
        (self, outcome)
    }

    fn ready(&self) -> bool {
        self.credits > 0 && self.connection.snapshot.lock().credits > 0
    }

    fn advance(&mut self, outcome: Result<AssignOutcome>) -> Step {
        match outcome {
            Ok(AssignOutcome::Issued) => self.credits -= 1,
            Ok(AssignOutcome::Deferred) if self.extra_pages > 0 => self.extra_pages -= 1,
            Ok(AssignOutcome::Deferred) => return Step::Yielded,
            Ok(AssignOutcome::Empty) => return Step::Done,
            Err(failure) => {
                // The connection may have committed a run before its reply was lost.
                Gateway::observe(&failure, Operation::Assign);
                return Step::Done;
            }
        }
        if self.ready() {
            Step::Continue
        } else {
            Step::Done
        }
    }
}

/// Drains credited connections for a recovery pass.
///
/// Returns `true` when every host drained cleanly and `false` when cancelled
/// or when any host yielded at [`EXTRA_PAGES_PER_HOST`].
pub(super) async fn drain(
    connections: Vec<Arc<ConnectionHandle>>,
    assignments: usize,
    stop: &CancellationToken,
) -> bool {
    let mut queue: VecDeque<_> = connections.into_iter().map(Host::new).collect();
    let mut running = FuturesUnordered::new();
    let mut all_drained = true;
    loop {
        while running.len() < assignments {
            let Some(host) = queue.pop_front() else { break };
            if host.ready() {
                running.push(host.assign());
            }
        }
        let next = tokio::select! {
            biased;
            () = stop.cancelled() => return false,
            next = running.next() => next,
        };
        let Some((mut host, outcome)) = next else {
            return all_drained;
        };
        match host.advance(outcome) {
            Step::Continue => queue.push_back(host),
            Step::Done => {}
            Step::Yielded => all_drained = false,
        }
    }
}
