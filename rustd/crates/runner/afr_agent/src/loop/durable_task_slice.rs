//! Native execution ceilings reserve time for judgment, capture and reporting.

use super::Harness;
use af_wire::durable_task::{DECISION_TIME, HANDOFF_TIME};
use std::time::Duration;

fn budget(deadline: Option<jiff::Timestamp>, now: jiff::Timestamp) -> Option<Duration> {
    af_core::clock::elapsed(now, deadline?)
        .checked_sub(HANDOFF_TIME)
        .filter(|remaining| !remaining.is_zero())
}

pub(super) async fn within_budget<T>(
    budget: Option<Duration>,
    work: impl Future<Output = crate::Result<T>>,
) -> crate::Result<T> {
    let budget = budget
        .filter(|remaining| !remaining.is_zero())
        .ok_or_else(crate::decision::unavailable)?;
    tokio::time::timeout(budget, work)
        .await
        .map_err(|source| crate::decision::boundary("task reply handoff deadline", source))?
}

impl Harness<'_, '_> {
    pub(super) fn durable_task_execution_budget(&self) -> Option<Duration> {
        let deadline = self.task.as_ref()?.execution_deadline?;
        budget(Some(deadline), af_core::clock::now())
    }

    /// The time this run may still work: what is left once its last goal check
    /// and its hand-off are kept. None once that time is over.
    pub(super) fn durable_task_working_time(&self) -> Option<Duration> {
        self.durable_task_execution_budget()?
            .checked_sub(DECISION_TIME)
            .filter(|left| !left.is_zero())
    }

    pub(super) fn durable_task_yield_due(&self) -> bool {
        self.depth == 0 && self.task.is_some() && self.durable_task_working_time().is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::{DECISION_TIME, HANDOFF_TIME, budget, within_budget};
    use std::time::Duration;

    #[test]
    fn budget_uses_native_ceiling_and_preserves_handoff_time() {
        let now = jiff::Timestamp::UNIX_EPOCH;
        assert_eq!(budget(None, now), None);
        assert_eq!(budget(Some(now), now), None);
        assert_eq!(
            budget(Some(af_core::clock::after(now, HANDOFF_TIME)), now),
            None
        );
        // A setup taking seven minutes has already spent those minutes; no new
        // clock is started after checkout and restore.
        let deadline = af_core::clock::after(now, Duration::from_mins(17));
        let after_setup = af_core::clock::after(now, Duration::from_mins(7));
        assert_eq!(
            budget(Some(deadline), after_setup),
            Some(Duration::from_mins(8))
        );
    }

    // Value: protects=ten minutes of work are ten minutes; fails_when=the time
    // kept for the goal check and the hand-off comes out of them.
    #[test]
    fn a_default_slice_leaves_the_goal_check_its_whole_time_after_the_work() {
        let now = jiff::Timestamp::UNIX_EPOCH;
        let work = Duration::from_mins(10);
        let deadline = af_core::clock::after(now, work + DECISION_TIME + HANDOFF_TIME);
        let at = |spent| budget(Some(deadline), af_core::clock::after(now, spent));
        assert!(at(Duration::from_secs(599)) > Some(DECISION_TIME));
        assert_eq!(at(work), Some(DECISION_TIME), "the slice yields here");
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_reply_finishes_before_capture_reserve_is_spent() -> crate::Result<()> {
        let now = jiff::Timestamp::UNIX_EPOCH;
        let deadline = af_core::clock::after(now, HANDOFF_TIME + Duration::from_secs(1));
        let started = tokio::time::Instant::now();
        let failure = within_budget(
            budget(Some(deadline), now),
            std::future::pending::<crate::Result<()>>(),
        )
        .await
        .err()
        .ok_or_else(crate::decision::unavailable)?;
        assert_eq!(started.elapsed(), Duration::from_secs(1));
        assert_eq!(
            failure.code(),
            af_core::error_code::INTERNAL_OPERATION_FAILED
        );
        assert!(std::error::Error::source(&failure).is_some());
        Ok(())
    }

    #[tokio::test]
    async fn absent_budget_does_not_poll_a_pending_reply() -> crate::Result<()> {
        let polled = std::cell::Cell::new(false);
        let work = async {
            polled.set(true);
            Ok(())
        };
        let failure = within_budget(None, work)
            .await
            .err()
            .ok_or_else(crate::decision::unavailable)?;
        assert!(!polled.get());
        assert_eq!(
            failure.code(),
            af_core::error_code::INTERNAL_OPERATION_FAILED
        );
        Ok(())
    }
}
