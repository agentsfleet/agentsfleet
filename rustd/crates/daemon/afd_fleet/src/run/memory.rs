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
//! Reads use a live fence observation. Capture holds the fleet grant row
//! (`FOR NO KEY UPDATE`), thread (`FOR SHARE`), and run (`FOR SHARE`) on the
//! write transaction, then rechecks the run after writing so expiry or
//! connection closure during a `memory.entries` lock wait rolls back cleanly.

use af_core::id::Uuid7;
use af_observability::verb_span::{CaptureStage, LoadStage, VerbClock};
use af_wire::memory::{
    MemoryDelta, MemoryLoadResponse, MemoryPushRequest, MemoryRecallRequest, MemoryRecallResponse,
};
use afd_memory::{Access, Captured};
use jiff::Timestamp;
use sqlx::{Acquire as _, PgConnection};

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

/// Capture target passed into [`RunService::capture_tx`]: standalone capture
/// resolves and locks the fleet row by run; report-side capture locks its
/// already-known fleet row.
#[derive(Clone, Copy)]
struct CaptureAsk<'a> {
    runner_id: &'a Uuid7,
    run_id: &'a Uuid7,
    fencing_token: u64,
    known_fleet: Option<&'a Uuid7>,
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
        let mut pooled = if self.memories.uses_pool(self.runs.pool()) {
            Some(self.runs.pool().acquire().await?)
        } else {
            None
        };
        let fenced = match pooled.as_deref_mut() {
            Some(conn) => {
                self.runs
                    .live_fence_for_run_on(conn, runner_id, run_id)
                    .await
            }
            None => self.runs.live_fence_for_run(runner_id, run_id).await,
        };
        clock.mark(LoadStage::Fence);
        let Some(scope) = fenced? else {
            return Err(run_not_found());
        };
        if !scope.fence.current() {
            return Err(superseded(&scope.fleet_id, None, scope.fence));
        }
        // Named only once the fence proves the run is this runner's.
        clock.agent(scope.fleet_id.as_str());
        let window = match pooled.as_deref_mut() {
            Some(conn) => {
                afd_memory::Memories::load_scoped_on(
                    conn,
                    &scope.fleet_id,
                    &scope.workspace_id,
                    scope.grants,
                )
                .await
            }
            None => {
                self.memories
                    .load_scoped(&scope.fleet_id, &scope.workspace_id, scope.grants)
                    .await
            }
        };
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
        let ask = CaptureAsk {
            runner_id,
            run_id,
            fencing_token: request.fencing_token,
            known_fleet: None,
        };
        self.capture_tx(ask, &request.memory, now, &mut clock).await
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
        let ask = CaptureAsk {
            runner_id: holder.runner_id,
            run_id: holder.run_id,
            fencing_token: holder.fencing_token,
            known_fleet: Some(holder.fleet_id),
        };
        self.capture_tx(ask, memory, now, clock).await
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

    async fn lock_and_verify_fence(
        &self,
        connection: &mut PgConnection,
        ask: CaptureAsk<'_>,
    ) -> Result<(Uuid7, Access)> {
        let (fleet_id, access) = match ask.known_fleet {
            Some(fleet_id) => {
                let access = afd_memory::Memories::lock_capture_on(connection, fleet_id)
                    .await?
                    .ok_or_else(run_not_found)?;
                (fleet_id.clone(), access)
            }
            None => self
                .runs
                .lock_fleet_for_run(connection, ask.runner_id, ask.run_id)
                .await?
                .ok_or_else(run_not_found)?,
        };
        let Some((live_fleet, fence)) = self
            .runs
            .live_fence_for_run_shared(connection, ask.runner_id, ask.run_id)
            .await?
        else {
            return Err(run_not_found());
        };
        if !fence.holds(ask.fencing_token) {
            return Err(superseded(&live_fleet, Some(ask.fencing_token), fence));
        }
        if live_fleet != fleet_id {
            return Err(run_not_found());
        }
        Ok((fleet_id, access))
    }

    async fn capture_tx(
        &self,
        ask: CaptureAsk<'_>,
        memory: &[MemoryDelta<'_>],
        now: Timestamp,
        clock: &mut VerbClock<CaptureStage>,
    ) -> Result<Captured> {
        let mut connection = self.runs.pool().acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(crate::error::query("begin memory capture"))?;
        let locked = self.lock_and_verify_fence(&mut tx, ask).await;
        clock.mark(CaptureStage::Fence);
        let (fleet_id, access) = locked?;
        clock.agent(fleet_id.as_str());
        // Locks stay held through commit; recheck expiry/connection closure
        // after any write that may have waited on a `memory.entries` row lock.
        let written: Result<Captured> = async {
            let captured = self
                .memories
                .capture_with_access_on(&mut tx, &fleet_id, &access, memory, now)
                .await?;
            if captured.stored > 0 {
                let rechecked = self
                    .runs
                    .live_fence_for_run_shared(&mut tx, ask.runner_id, ask.run_id)
                    .await?;
                if !rechecked
                    .is_some_and(|(live, fence)| live == fleet_id && fence.holds(ask.fencing_token))
                {
                    return Err(stale_fence());
                }
            }
            tx.commit()
                .await
                .map_err(crate::error::query("commit fenced memory"))?;
            captured.record();
            Ok(captured)
        }
        .await;
        clock.mark(CaptureStage::MemoryWrite);
        if written.is_err() {
            af_observability::producers::memory::push_failed();
        }
        let counted = written?;
        log_captured(&fleet_id, counted);
        Ok(counted)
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
        // Fence connection drops before recall_scoped so no pool slot is held
        // across external embedding HTTP calls or writer-name queries.
        let Some(scope) = self.runs.live_fence_for_run(runner_id, run_id).await? else {
            return Err(run_not_found());
        };
        if !scope.fence.holds(request.fencing_token) {
            return Err(superseded(
                &scope.fleet_id,
                Some(request.fencing_token),
                scope.fence,
            ));
        }
        Ok(self
            .memories
            .recall_scoped(
                &scope.fleet_id,
                &scope.workspace_id,
                scope.grants,
                &request.query,
                request.limit,
            )
            .await?)
    }
}

/// The CONTENT is never logged — only the tallies and the scope.
fn log_captured(fleet_id: &Uuid7, counted: Captured) {
    let fleet_id = fleet_id.as_str();
    let Captured {
        stored,
        skipped,
        unpublished,
        swept,
    } = counted;
    tracing::debug!(
        fleet_id,
        stored,
        skipped,
        unpublished,
        swept,
        event = EVENT_CAPTURED,
        "a run's memory was persisted"
    );
}

/// The refusal a fenced memory verb answers, logged once for every caller.
fn superseded(fleet_id: &Uuid7, fencing_token: Option<u64>, fence: Fence) -> crate::Error {
    let (fleet_id, own, live_seq) = (fleet_id.as_str(), fence.own(), fence.live_seq());
    tracing::debug!(
        fleet_id,
        fencing_token,
        own,
        live_seq,
        event = EVENT_FENCED,
        "a superseded run, or a token not its own, reached memory; nothing was read or stored"
    );
    stale_fence()
}
