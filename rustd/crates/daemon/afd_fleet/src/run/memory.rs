//! The runner's memory verbs: what a run is seeded with, what it learned, and
//! what it asks for past its window.
//!
//! # They authorize differently
//!
//! Load asks "does this runner hold a live run on this fleet, and has no
//! reassignment moved the fleet past it" — a read of a fleet's own memory by the
//! runner currently running it.
//!
//! Capture and recall ask more. The body names the run, exactly as a report
//! does; the statement cross-checks that run against the path's fleet, so a
//! runner cannot reach one fleet's memory holding another's run; and the
//! token is fenced by the rule report and renew apply — it must be the run's
//! own, and the run must still hold the fleet — so a holder a reassignment has
//! already superseded reads and writes nothing, whatever token it presents.
//!
//! The fence statements in [`crate::run::fence`] scope the run to this
//! runner and fleet; `Fence::current` and `Fence::holds` then apply the
//! supersession and own-token rule report and renew share. Past the fence,
//! memory is `afd_memory`'s: the grants, the store and the window are decided
//! there.
//!
//! # Capture authority spans its write
//!
//! Reads use a live fence observation. Capture holds the fleet grant row and
//! the run on the write transaction, then rechecks the run after writing.
//! A reassignment waits for that transaction, and a delayed superseded capture
//! cannot replace the new holder's entry.

use af_core::id::Uuid7;
use af_observability::verb_span::{CaptureStage, LoadStage, VerbClock};
use af_wire::memory::{
    MemoryDelta, MemoryLoadResponse, MemoryPushRequest, MemoryRecallRequest, MemoryRecallResponse,
};
use afd_memory::{Access, Captured};
use jiff::Timestamp;
use sqlx::{Acquire as _, PgConnection, Postgres, Transaction};

use crate::error::{Result, run_not_found, stale_fence};
use crate::run::fence::Fence;
use crate::run::pull::RunService;

/// The run a memory write is fenced on, by its four names.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Holder<'a> {
    pub(crate) runner_id: &'a Uuid7,
    pub(crate) fleet_id: &'a Uuid7,
    pub(crate) run_id: &'a Uuid7,
    pub(crate) fencing_token: u64,
}

/// A run's memory was persisted.
const EVENT_CAPTURED: &str = "memory_captured";

/// A memory verb was fenced out — a superseded run, or a token not the
/// run's own — and nothing was read or written.
const EVENT_FENCED: &str = "memory_verb_fenced";

impl RunService {
    /// The memory window that seeds one run.
    ///
    /// # Errors
    /// Refuses a runner not holding `run_id` live, and one whose run its row
    /// has moved past. Reports a memory store that would not answer.
    pub async fn load(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
    ) -> Result<MemoryLoadResponse<'static>> {
        let mut clock = VerbClock::<LoadStage>::start();
        let fenced = self.runs.live_fence_for_run(runner_id, run_id).await;
        clock.mark(LoadStage::Fence);
        let Some((fleet_id, fence)) = fenced? else {
            return Err(run_not_found());
        };
        if !fence.current() {
            return Err(superseded(&fleet_id, None, fence));
        }
        // Named only once the fence proves the run is this runner's.
        clock.agent(fleet_id.as_str());
        let window = self.memories.load(&fleet_id).await;
        clock.mark(LoadStage::MemoryRead);
        Ok(window?)
    }

    /// Persist what one run learned.
    ///
    /// # Errors
    /// Refuses a run that is not this runner's, and a holder its row has
    /// superseded. Reports a store that would not answer. A delta refused for
    /// its shape, or a share from a fleet that may not publish, is COUNTED, not
    /// an error — one such entry must not lose a run's whole memory.
    pub async fn capture(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        request: &MemoryPushRequest<'_>,
        now: Timestamp,
    ) -> Result<Captured> {
        let mut clock = VerbClock::<CaptureStage>::start();
        let fleet_id = self.fenced(runner_id, run_id, request.fencing_token).await;
        clock.mark(CaptureStage::Fence);
        let fleet_id = fleet_id?;
        let holder = Holder {
            runner_id,
            fleet_id: &fleet_id,
            run_id,
            fencing_token: request.fencing_token,
        };
        self.capture_tx(holder, &request.memory, now, &mut clock, false)
            .await
    }

    /// [`RunService::capture`]'s fence and write, for a caller holding the parts
    /// rather than a push body: the report verb, whose body carries the run's
    /// memory beside its result. Marks the fence and the write on `clock`.
    ///
    /// Proves the run fence directly inside the write transaction after locking
    /// the fleet grants, avoiding an unlocked pre-check round-trip while
    /// keeping `run_not_found`, `stale_fence`, `fleet_id`, and `push_failed`
    /// semantics identical.
    pub(crate) async fn capture_for(
        &self,
        holder: Holder<'_>,
        memory: &[MemoryDelta<'_>],
        now: Timestamp,
        clock: &mut VerbClock<CaptureStage>,
    ) -> Result<Captured> {
        self.capture_tx(holder, memory, now, clock, true).await
    }

    /// Test entry point exercising [`Self::capture_for`] directly with an
    /// explicit `fleet_id` holder.
    ///
    /// # Errors
    /// Same as [`Self::capture`].
    #[cfg(feature = "test-util")]
    pub async fn capture_for_fleet(
        &self,
        runner_id: &Uuid7,
        fleet_id: &Uuid7,
        run_id: &Uuid7,
        request: &MemoryPushRequest<'_>,
        now: Timestamp,
    ) -> Result<Captured> {
        let holder = Holder {
            runner_id,
            fleet_id,
            run_id,
            fencing_token: request.fencing_token,
        };
        let mut clock = VerbClock::<CaptureStage>::untimed();
        self.capture_for(holder, &request.memory, now, &mut clock)
            .await
    }

    async fn capture_tx(
        &self,
        holder: Holder<'_>,
        memory: &[MemoryDelta<'_>],
        now: Timestamp,
        clock: &mut VerbClock<CaptureStage>,
        record_fence: bool,
    ) -> Result<Captured> {
        let mut connection = self.runs.pool().acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(crate::error::query("begin memory capture"))?;
        let access = afd_memory::Memories::lock_capture_on(&mut tx, holder.fleet_id)
            .await?
            .ok_or_else(run_not_found)?;
        let fenced = self.verify_locked_fence(&mut tx, holder).await;
        if record_fence {
            clock.mark(CaptureStage::Fence);
        }
        fenced?;
        clock.agent(holder.fleet_id.as_str());
        let written = self
            .write_and_commit(tx, holder, &access, memory, now)
            .await;
        clock.mark(CaptureStage::MemoryWrite);
        if written.is_err() {
            af_observability::producers::memory::push_failed();
        }
        let counted = written?;
        log_captured(holder.fleet_id, counted);
        Ok(counted)
    }

    async fn verify_locked_fence(
        &self,
        connection: &mut PgConnection,
        holder: Holder<'_>,
    ) -> Result<()> {
        let Some((fleet_id, fence)) = self
            .runs
            .live_fence_for_run_shared(connection, holder.runner_id, holder.run_id)
            .await?
        else {
            return Err(run_not_found());
        };
        if !fence.holds(holder.fencing_token) {
            return Err(superseded(&fleet_id, Some(holder.fencing_token), fence));
        }
        if &fleet_id != holder.fleet_id {
            return Err(run_not_found());
        }
        Ok(())
    }

    async fn write_and_commit(
        &self,
        mut tx: Transaction<'_, Postgres>,
        holder: Holder<'_>,
        access: &Access,
        memory: &[MemoryDelta<'_>],
        now: Timestamp,
    ) -> Result<Captured> {
        let captured = self
            .memories
            .capture_with_access_on(&mut tx, holder.fleet_id, access, memory, now)
            .await?;
        let rechecked = self
            .runs
            .live_fence_for_run_shared(&mut tx, holder.runner_id, holder.run_id)
            .await?;
        if !rechecked.is_some_and(|(fleet_id, fence)| {
            &fleet_id == holder.fleet_id && fence.holds(holder.fencing_token)
        }) {
            return Err(stale_fence());
        }
        tx.commit()
            .await
            .map_err(crate::error::query("commit fenced memory"))?;
        captured.record();
        Ok(captured)
    }

    /// The fleet's entries holding the request's query, and — for a fleet
    /// granted to read shared memory — the workspace's shared ones.
    ///
    /// # Errors
    /// As [`RunService::capture`]'s fence, and a store that would not answer.
    pub async fn recall(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        request: &MemoryRecallRequest<'_>,
    ) -> Result<MemoryRecallResponse<'static>> {
        let fleet_id = self
            .fenced(runner_id, run_id, request.fencing_token)
            .await?;
        Ok(self
            .memories
            .recall(&fleet_id, &request.query, request.limit)
            .await?)
    }

    /// Proves `run_id` is this runner's live run, that its row has not moved
    /// past it, and that `token` is its own, returning the run's fleet.
    async fn fenced(&self, runner_id: &Uuid7, run_id: &Uuid7, token: u64) -> Result<Uuid7> {
        let Some((fleet_id, fence)) = self.runs.live_fence_for_run(runner_id, run_id).await? else {
            return Err(run_not_found());
        };
        if !fence.holds(token) {
            return Err(superseded(&fleet_id, Some(token), fence));
        }
        Ok(fleet_id)
    }
}

/// The CONTENT is never logged — only the tallies and the scope.
fn log_captured(fleet_id: &Uuid7, counted: Captured) {
    let fleet = fleet_id.as_str();
    let Captured {
        stored,
        skipped,
        unpublished,
        swept,
    } = counted;
    {
        let (fleet_id, event, message) = (
            &fleet,
            &EVENT_CAPTURED,
            format_args!("a run's memory was persisted"),
        );
        tracing::debug!(
            message,
            fleet_id,
            stored,
            skipped,
            unpublished,
            swept,
            event
        );
    };
}

/// The refusal a fenced memory verb answers, logged once for every caller.
///
/// `token` is what the request presented; a load presents none. `own`
/// beside it tells a superseded run (`own` below `live_seq`) from a token
/// that is not the run's.
fn superseded(fleet_id: &Uuid7, token: Option<u64>, fence: Fence) -> crate::Error {
    let fleet = fleet_id.as_str();
    let own = fence.own();
    let live_seq = fence.live_seq();
    {
        let (fleet_id, fencing_token, event, message) = (
            &fleet,
            &token,
            &EVENT_FENCED,
            format_args!(
                "a superseded run, or a token not its own, reached memory; nothing was read or stored"
            ),
        );
        tracing::debug!(message, fleet_id, fencing_token, own, live_seq, event);
    };
    stale_fence()
}
