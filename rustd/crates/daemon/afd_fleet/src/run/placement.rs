//! One native assignment: a fleet's turn, tagged for the runner.

use af_core::id::Uuid7;
use af_observability::verb_span::{AssignStage, VerbClock};
use af_wire::run::TaggedRun;

use super::RunService;
use super::{AssignRequest, AssignedRun};
use crate::Result;

/// State the gateway keeps outside its cancellable assignment future.
/// Only a failure before writer handoff proves a frame was never sent.
#[derive(Debug)]
pub struct AssignmentPass<'a> {
    pub(super) clock: &'a mut VerbClock<AssignStage>,
    pub(super) attempt: Option<(Uuid7, Uuid7, u64)>,
}

impl<'a> AssignmentPass<'a> {
    /// Starts a single selection with no attempt to release.
    pub const fn new(clock: &'a mut VerbClock<AssignStage>) -> Self {
        Self {
            clock,
            attempt: None,
        }
    }

    /// The proposed run, turn and fence. The database decides whether this
    /// attempt actually committed and is still held at that fence.
    #[must_use]
    pub const fn attempt(&self) -> Option<&(Uuid7, Uuid7, u64)> {
        self.attempt.as_ref()
    }
}

impl RunService {
    /// Serialize the assignment inside the values that own its borrowed fields.
    /// The returned metadata carries its target without another database lookup.
    /// Marks each assignment stage it reaches on the pass clock; a pass that selects
    /// nothing marks none.
    ///
    /// # Errors
    /// Preserves host selection, policy, billing and durable placement failures.
    pub async fn assign_with<T, F>(
        &self,
        mut request: AssignRequest<'_>,
        pass: &mut AssignmentPass<'_>,
        mut emit: F,
    ) -> Result<Option<T>>
    where
        T: Send,
        F: for<'a> FnMut(TaggedRun<'a>, AssignedRun) -> T + Send,
    {
        pass.attempt = None;
        if request.degraded {
            return Ok(None);
        }
        self.assign_fleet_with(&mut request, None, pass, |run, metadata| {
            emit(TaggedRun::Fleet(Box::new(run)), metadata)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use crate::run::test_dead;

    // Value: protects=a degraded runner is answered no work before any
    // datastore is asked; fails_when=the degraded guard moves after selection,
    // which this dead pool refuses; seam=`assign_with` over datastores nobody
    // answers on.
    #[tokio::test]
    async fn a_degraded_runner_is_given_no_run() {
        let mut emitted = 0;

        let answer = test_dead::plane()
            .assign_with(
                crate::run::AssignRequest {
                    runner: &test_dead::id(9),
                    parked: &[],
                    degraded: true,
                    credits: 1,
                    now: test_dead::AT,
                    recovery: None,
                },
                &mut crate::run::AssignmentPass::new(
                    &mut af_observability::verb_span::VerbClock::untimed(),
                ),
                |_run, _metadata| emitted += 1,
            )
            .await;

        assert!(matches!(answer, Ok(None)), "{:?}", answer.err());
        assert_eq!(emitted, 0, "a degraded runner receives no assignment");
    }
}
