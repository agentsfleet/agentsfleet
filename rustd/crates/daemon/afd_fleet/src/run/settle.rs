//! The run a report is about, read for a report whose stream session kept
//! no facts from the assignment. The report itself commits in one statement
//! ([`super::commit`]).

use af_core::id::Uuid7;
use jiff::Timestamp;

use crate::error::{Result, query};
use crate::run::affinity::Fence;
use crate::run::sql;
use crate::run::store::Runs;

/// Statement name, for the context a query failure carries.
const CONTEXT_LOAD: &str = "report run load";

/// The run a report is about, as the row holds it.
///
/// Every identifier is a [`Uuid7`] rather than a string: the columns are
/// `uuid` and the finalize path passes them to four
/// more statements, so parsing once here is what stops a malformed one reaching
/// a `::uuid` cast four frames down and failing as a query error instead of as
/// the data fault it is.
#[derive(Debug, Clone)]
pub struct Reported {
    /// The `loops.threads` row this run executes.
    pub lane_id: Uuid7,
    /// The lane category (`chat`, `task`, `subagent`).
    pub lane_type: String,
    /// Direct parent lane when `lane_type == "subagent"`.
    pub parent_lane_id: Option<Uuid7>,
    /// The fleet whose thread this run holds.
    pub fleet_id: Uuid7,
    /// The workspace the work belongs to.
    pub workspace_id: Uuid7,
    /// The tenant whose wallet the settle draws on.
    pub tenant_id: Uuid7,
    /// The event that was executed — the ledger's logical id.
    pub turn_id: Uuid7,
    /// Who or what raised the event.
    pub actor: String,
    /// Whether this turn owes a dashboard reply to another fleet.
    pub addressed: bool,
    /// The billing posture resolved at issue.
    pub posture: String,
    /// The provider resolved at issue.
    pub provider: String,
    /// The model resolved at issue.
    pub model: String,
    /// The token this run was issued under — what the settle is fenced on.
    pub fence: Fence,
    /// When the run was issued, on this daemon's clock.
    pub run_created_at: Timestamp,
    /// When the event it runs was created, as the run row copied it.
    pub turn_created_at: Timestamp,
    /// Whether this run serves a durable task (keeps report transactional).
    pub durable_task: bool,
    /// The catalogue version the report read beside the run; `None` prices
    /// from an uncached read.
    pub catalogue_version: Option<i64>,
}

impl Reported {
    /// Whether this reported attempt ran on a cross-turn async subagent lane.
    #[must_use]
    pub fn is_subagent(&self) -> bool {
        self.lane_type == af_core::lane::lane_type::SUBAGENT
    }
}

impl Runs {
    /// The run `run_id` names, if it belongs to `runner_id`.
    ///
    /// `Ok(None)` for both "no such run" and "somebody else's run" — the
    /// statement's `runner_id` predicate cannot tell them apart, which is
    /// deliberate. See [`sql::report::SELECT_RUN_FOR_REPORT`].
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn load_for_report(
        &self,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<Reported>> {
        let mut connection = self.pool().acquire().await?;
        let found: Option<RunForReport> = sqlx::query_as(sql::report::SELECT_RUN_FOR_REPORT)
            .bind(run_id)
            .bind(runner_id)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        Ok(found.map(RunForReport::into_reported))
    }
}

/// [`sql::report::SELECT_RUN_FOR_REPORT`]'s row.
#[derive(sqlx::FromRow)]
struct RunForReport {
    thread_id: Uuid7,
    thread_type: String,
    parent_thread_id: Option<Uuid7>,
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    tenant_id: Uuid7,
    turn_id: Uuid7,
    actor: String,
    addressed: bool,
    posture: String,
    provider: String,
    model: String,
    fencing_token: i64,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    created_at: Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    turn_created_at: Timestamp,
    durable_task: bool,
    catalogue_version: Option<i64>,
}

impl RunForReport {
    fn into_reported(self) -> Reported {
        Reported {
            lane_id: self.thread_id,
            lane_type: self.thread_type,
            parent_lane_id: self.parent_thread_id,
            fleet_id: self.fleet_id,
            workspace_id: self.workspace_id,
            tenant_id: self.tenant_id,
            turn_id: self.turn_id,
            actor: self.actor,
            addressed: self.addressed,
            posture: self.posture,
            provider: self.provider,
            model: self.model,
            fence: Fence::from_i64(self.fencing_token),
            run_created_at: self.created_at,
            turn_created_at: self.turn_created_at,
            durable_task: self.durable_task,
            catalogue_version: self.catalogue_version,
        }
    }
}
