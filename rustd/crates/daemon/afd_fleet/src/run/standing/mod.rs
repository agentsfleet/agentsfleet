//! The run a runner verb names, proved before the verb touches its fleet.
//!
//! The schedules and messages verbs act on a fleet the request never names:
//! the runner names its RUN, and the fleet, the workspace and the event are
//! read from the run row. A body therefore cannot reach another fleet's
//! schedules or another event's thread, and a holder a reassignment has superseded
//! is refused before anything is read or written on its behalf.

use af_core::id::Uuid7;

use crate::error::{Result, query, run_not_found, stale_fence};
use crate::run::pull::RunService;
use crate::run::sql;
use crate::run::sql::standing::SELECT_STANDING;
use crate::run::store::Runs;

/// Statement name, for the context a query failure carries.
const CONTEXT_STANDING: &str = "run standing lookup";

/// A superseded holder reached a run verb, and nothing was done for it.
const EVENT_FENCED: &str = "run_verb_fenced";

/// A run this runner holds live, and the fleet's current holder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    /// The run itself.
    pub run_id: Uuid7,
    /// The `loops.threads` row this run executes (`fleet_id` for chat, `durable_task_id`
    /// for tasks, or child lane `UUIDv7` for cross-turn subagents).
    pub lane_id: Uuid7,
    /// The fleet it runs.
    pub fleet_id: Uuid7,
    /// The fleet's saved name when standing was proved.
    pub fleet_name: String,
    /// The fleet's status (`active`, `archived`, …) when standing was proved.
    pub fleet_status: String,
    /// The workspace that fleet belongs to.
    pub workspace_id: Uuid7,
    /// The tenant owning the fleet and wallet.
    pub tenant_id: Uuid7,
    /// The model resolved at run issue.
    pub model: String,
    /// The event it is running, as the ledger names it.
    pub turn_id: Uuid7,
    /// Who woke the fleet for that event, as the ledger recorded it: a
    /// schedule's fire reads `cron:<schedule_id>`.
    pub actor: String,
    /// Newest first, at most three masked message fingerprints from a fleet actor.
    pub exchange: Vec<String>,
    /// The turn's recorded `(reply_provider, reply_address)`, when present.
    pub reply: Option<(String, String)>,
}

impl Standing {
    /// Whether the fleet was active when standing was proved.
    #[must_use]
    pub fn fleet_is_active(&self) -> bool {
        self.fleet_status == sql::FLEET_STATUS_ACTIVE
    }
}

/// One row from [`SELECT_STANDING`]: [`LiveRun`] plus the unlocked fleet name
/// and status and the turn's recorded reply target.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct StandingRow {
    #[sqlx(flatten)]
    run: LiveRun,
    fleet_name: String,
    fleet_status: String,
    reply_provider: Option<String>,
    reply_address: Option<String>,
    exchange: Option<Vec<String>>,
}

/// A run row as the `live_run.sql` statements read it, before the fence
/// is applied: what the standing proof and the tool-call records both read.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct LiveRun {
    /// The thread executing this run.
    #[sqlx(rename = "thread_id")]
    pub(crate) lane_id: Uuid7,
    /// The fleet the run runs.
    pub(crate) fleet_id: Uuid7,
    /// The workspace that fleet belongs to.
    pub(crate) workspace_id: Uuid7,
    /// The tenant owning the run.
    pub(crate) tenant_id: Uuid7,
    /// The model resolved at issue.
    pub(crate) model: String,
    /// The event the run runs.
    pub(crate) turn_id: Uuid7,
    /// Who woke the fleet for that event.
    pub(crate) actor: String,
    /// The run's own fencing token, which keys every row it writes.
    pub(crate) fence: i64,
    /// The fleet's live sequence.
    pub(crate) live_seq: i64,
}

impl LiveRun {
    /// Whether this run still holds the fleet, and `presented` is its own
    /// token.
    ///
    /// The one fence rule every run-addressed verb applies: the tool-call
    /// records read it under a row lock, the schedules and messages verbs
    /// without.
    pub(crate) fn holds(&self, presented: u64) -> bool {
        fence_holds(self.fence, self.live_seq, presented)
    }
}

/// The fence rule itself: the run's own token is the fleet's live one, and
/// it is the token `presented`.
pub(crate) fn fence_holds(fence: i64, live_seq: i64, presented: u64) -> bool {
    fence_current(fence, live_seq) && u64::try_from(fence).is_ok_and(|own| own == presented)
}

/// Its first half, for a verb that presents no token (a load): no reassignment
/// has moved the fleet past the run whose own token is `fence`.
pub(crate) const fn fence_current(fence: i64, live_seq: i64) -> bool {
    fence >= live_seq
}

impl RunService {
    /// Proves `run_id` is `runner_id`'s live run, and the fleet's current
    /// holder under the presented token.
    ///
    /// Takes the run by value: the proved standing carries it on, so the
    /// verb that asked does not hold a second copy.
    ///
    /// # Errors
    /// Refuses a run that is not this runner's or not live, and a holder the
    /// fleet has superseded. Reports a datastore that would not answer, and a
    /// stored identifier this daemon cannot read.
    pub async fn standing(
        &self,
        runner_id: &Uuid7,
        run_id: Uuid7,
        presented: u64,
    ) -> Result<Standing> {
        self.standing_with_peer(runner_id, run_id, presented, None)
            .await
    }

    /// As [`Self::standing`], with the last exchange only for a steer back
    /// to the fleet that woke this run. Other callers pass no peer.
    ///
    /// # Errors
    /// As for [`Self::standing`].
    pub async fn standing_with_peer(
        &self,
        runner_id: &Uuid7,
        run_id: Uuid7,
        presented: u64,
        peer: Option<&Uuid7>,
    ) -> Result<Standing> {
        let Some(read) = self.runs.standing_row(runner_id, &run_id, peer).await? else {
            return Err(run_not_found());
        };
        if !read.run.holds(presented) {
            let fleet_id = read.run.fleet_id.as_str();
            let live_seq = read.run.live_seq;
            {
                let (fencing_token, event) = (&presented, &EVENT_FENCED);
                tracing::debug!(fleet_id, fencing_token, live_seq, event);
            };
            return Err(stale_fence());
        }
        Ok(Standing {
            run_id,
            lane_id: read.run.lane_id,
            fleet_id: read.run.fleet_id,
            fleet_name: read.fleet_name,
            fleet_status: read.fleet_status,
            workspace_id: read.run.workspace_id,
            tenant_id: read.run.tenant_id,
            model: read.run.model,
            turn_id: read.run.turn_id,
            actor: read.run.actor,
            exchange: read.exchange.unwrap_or_default(),
            reply: read.reply_provider.zip(read.reply_address),
        })
    }
}

impl Runs {
    /// The run `run_id`, if `runner_id` holds it live.
    async fn standing_row(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        peer: Option<&Uuid7>,
    ) -> Result<Option<StandingRow>> {
        let mut connection = self.pool().acquire().await?;
        sqlx::query_as(SELECT_STANDING)
            .bind(run_id)
            .bind(runner_id)
            .bind(sql::RUN_STATUS_ACTIVE)
            .bind(peer.map(afd_turns::view::fleet_actor))
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_STANDING))
    }
}

#[cfg(test)]
mod tests;
