//! The renew verb: a live run pushing its own kill deadline forward.
//!
//! What makes this more than a `SET run_expires_at` is that reassignability
//! and the kill deadline live on two different rows — see
//! [`crate::run::sql::meter::METER_RUN`]. Both move together under one fence,
//! or the runner is told the run is gone.
//!
//! # Three gates, three postures, all stated here
//!
//! The tenant's balance and the fleet's ceiling both gate a renewal, and they
//! fail in opposite directions on purpose:
//!
//! A datastore fault reading either one ADMITS the renewal. A metering outage
//! must not kill every run in flight, and a run admitted for one more slice is
//! recoverable where a killed agent is not.
//!
//! A stored budget that will not PARSE refuses. A ceiling this daemon cannot
//! read is not a ceiling it may ignore, and unlike an outage it will not clear
//! on its own.
//!
//! The two postures are the shape of this file: each gate answers a value or
//! an [`Error`](crate::Error), and the posture is applied once, where a reader
//! can see both halves at once.

use af_core::id::Uuid7;
use af_wire::report::RenewRequest;
use jiff::Timestamp;

use crate::error::{Result, query, run_cancelled, run_lost, run_not_found};
use crate::run::pull::RunService;
use crate::run::sql;
use crate::run::sql::meter::Metering;
use crate::run::store::Runs;
use crate::run::usage::{self, Pricing};
use afd_billing::Nanos;
use afd_billing::biller::Settlement;

/// Statement name, for the context a query failure carries.
const CONTEXT_LOAD: &str = "renew run load";

mod batch;
mod extend;

pub use self::batch::{FALLBACK_RENEWALS_IN_FLIGHT, Renewals, funds_due, funds_due_every};

/// The run a renewal is about, as the row holds it.
#[derive(Debug, Clone)]
pub struct Renewing {
    /// A committed Kill survives notification loss and refuses the next renewal.
    pub cancelled: bool,
    /// The tenant whose balance gates the renewal.
    pub tenant_id: Uuid7,
    /// The fleet whose own ceiling gates it too.
    pub fleet_id: Uuid7,
    /// The workspace the ceiling is scoped in.
    pub workspace_id: Uuid7,
    /// The billing posture resolved at issue.
    pub posture: String,
    /// The provider resolved at issue.
    pub provider: String,
    /// The model resolved at issue.
    pub model: String,
    /// Whether the run is still `active`.
    pub status: String,
    /// Whether this run owns a durable task.
    pub is_durable_task: bool,
    /// Catalogue version read alongside the run, when available for price caching.
    pub catalogue_version: Option<i64>,
}

/// What the extend-and-meter statement decided.
///
/// Only an extended run carries a new deadline. Refused authority may still
/// carry known usage that must settle without granting another execution slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Renewed {
    /// A committed Kill forbids another execution slice.
    Cancelled,
    /// Both rows advanced. Carries the new deadline and the slice's usage line,
    /// logged in the same transaction and still to be settled; `None` when the
    /// slice measured nothing.
    Extended {
        /// The instant both rows now expire at.
        expires_at: Timestamp,
        /// The slice's priced line, as its biller charges it.
        settlement: Option<Box<Settlement>>,
    },
    /// The run is no longer this runner's, only half the extend applied, or
    /// its durable task's own execution limit passed.
    Lost,
}

impl Runs {
    /// The run `run_id` names, if it belongs to `runner_id`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, and a row whose identifier
    /// columns are not identifiers. A transient fault here must NOT become a
    /// 404 — that would kill a healthy long-running child over a pool blip,
    /// which is why this propagates rather than answering `None`.
    pub async fn load_for_renew(
        &self,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<Renewing>> {
        let mut connection = self.pool().acquire().await?;
        Self::load_for_renew_on(&mut connection, run_id, runner_id).await
    }

    pub(crate) async fn load_for_renew_on(
        connection: &mut sqlx::PgConnection,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<Renewing>> {
        let found: Option<RunForRenew> = sqlx::query_as(sql::renew::SELECT_RUN_FOR_RENEW)
            .bind(run_id)
            .bind(runner_id)
            .fetch_optional(connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        Ok(found.map(Renewing::from))
    }
}

/// The column of [`sql::meter::METER_RUN`]'s answer a renewal reads.
///
/// A run that did not advance is `Lost`, whatever failed: it is not ours, not
/// active, its fence moved, or a durable task's own limit passed. No run ends
/// at an age, so no refusal says the runner's result is still wanted.
#[derive(sqlx::FromRow)]
pub(crate) struct RenewAnswer {
    new_until: Option<jiff_sqlx::Timestamp>,
}

impl RenewAnswer {
    /// The new deadline, when both rows advanced.
    pub(crate) fn extended(&self) -> Option<Timestamp> {
        self.new_until.map(jiff_sqlx::Timestamp::to_jiff)
    }
}

/// [`sql::renew::SELECT_RUN_FOR_RENEW`]'s row, retaining native identifiers.
#[derive(sqlx::FromRow)]
struct RunForRenew {
    cancelled: bool,
    tenant_id: Uuid7,
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    posture: String,
    provider: String,
    model: String,
    status: String,
    is_durable_task: bool,
    catalogue_version: Option<i64>,
}

impl From<RunForRenew> for Renewing {
    fn from(row: RunForRenew) -> Self {
        Self {
            cancelled: row.cancelled,
            tenant_id: row.tenant_id,
            fleet_id: row.fleet_id,
            workspace_id: row.workspace_id,
            posture: row.posture,
            provider: row.provider,
            model: row.model,
            status: row.status,
            is_durable_task: row.is_durable_task,
            catalogue_version: row.catalogue_version,
        }
    }
}

impl RunService {
    /// Extend one live run, metering the slice since its last renewal.
    ///
    /// Answers the new deadline and what the slice drained.
    ///
    /// # Errors
    /// Refuses a run that is not this runner's, one that is no longer active,
    /// and one whose tenant or fleet has run out of money — each with its own
    /// registry code, because the runner acts
    /// differently on every one. Also reports a datastore that would not
    /// answer, which the runner retries at its next renewal tick rather than
    /// treating as terminal.
    pub async fn renew(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        request: RenewRequest,
        now: Timestamp,
    ) -> Result<(Timestamp, Nanos)> {
        let Some(run) = self.runs.load_for_renew(run_id, runner_id).await? else {
            return Err(run_not_found());
        };
        let run_key = run_id;
        let posture = Pricing::posture_of(&run.posture)?;
        let cached = self
            .runs
            .prices()
            .try_get_or_load(
                self.runs.pool(),
                posture,
                &run.provider,
                &run.model,
                run.catalogue_version,
            )
            .await;
        let admission = if run.cancelled {
            Err(run_cancelled())
        } else if run.status == sql::RUN_STATUS_ACTIVE {
            let estimate = match &cached {
                Ok(pricing) => afd_billing::Accounts::estimate_from_with(
                    pricing.book(),
                    posture,
                    now,
                    self.runs.limits().billing_rates,
                )
                .map_err(|fault| std::sync::Arc::new(crate::Error::from(fault))),
                Err(fault) => Err(std::sync::Arc::clone(fault)),
            };
            self.funds_cover_at(&run, run_key, run_id.as_str(), estimate)
                .await
        } else {
            Err(run_lost())
        };
        let pricing = match cached {
            Ok(pricing) => pricing,
            Err(_fault) => std::sync::Arc::new(
                Pricing::load(
                    self.runs.pool(),
                    posture,
                    &run.provider,
                    &run.model,
                    run_id.as_str(),
                )
                .await,
            ),
        };
        if let Err(refusal) = admission {
            let _known = self
                .runs
                .record_known_requests(runner_id, run_key, &pricing, &request.requests.0, now)
                .await?;
            return Err(refusal);
        }
        let metering = Metering {
            run_id,
            runner_id,
            requests: &request.requests.0,
        };
        match self
            .runs
            .extend_for(metering, run_key, &pricing, now, run.is_durable_task)
            .await?
        {
            Renewed::Extended {
                expires_at,
                settlement,
            } => Ok((expires_at, usage::charged(settlement.as_deref()))),
            Renewed::Cancelled => Err(run_cancelled()),
            Renewed::Lost => Err(run_lost()),
        }
    }
}
