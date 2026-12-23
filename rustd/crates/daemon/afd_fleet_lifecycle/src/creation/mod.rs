//! A fleet's create, read, change and delete.
//!
//! A person's first message writes the fleet, its thread and its first turn in
//! one transaction ([`create`]); nothing is set up before it works. A change
//! takes the row's strong tag, and a delete ends its live runs and removes it.

mod create;
mod delete;
mod files;
mod model;
mod models;
mod patch;
mod read;
mod sql;
mod triggers;

pub use delete::HeldDelete;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_approval::{AccessRestrictions, FleetRepositories};
use afd_db::Db;
use afd_turns::Turns;
use sqlx::PgConnection;

use crate::{
    Result,
    error::{ErrorKind, query},
    tuning::FleetTuning,
};

/// A workspace's fleets as a person creates, reads, changes and deletes them,
/// and the model choices a fleet may run on.
#[derive(Debug, Clone)]
pub struct Creations {
    pub(crate) database: Db,
    pub(crate) entropy: Entropy,
    turns: Turns,
    restrictions: AccessRestrictions,
    repositories: FleetRepositories,
    pub(crate) tuning: FleetTuning,
    /// The deployment's list page (`[api]`): what a model list serves.
    pub(crate) list_page: af_validate::Ceiling,
    /// Platform system workspace, fenced against tenant fleet creation (`UZ-AGT-029`).
    pub(crate) system_workspace: Option<Uuid7>,
}

impl Creations {
    /// Shares the daemon's pool, entropy and turn ledger. The ledger's bus
    /// carries the wake a new fleet's first turn rings and the notices a
    /// workspace's open walls read.
    #[must_use]
    pub fn new(database: Db, entropy: Entropy, turns: Turns) -> Self {
        Self {
            restrictions: AccessRestrictions::new(database.clone(), entropy.clone()),
            repositories: FleetRepositories::new(database.clone(), entropy.clone()),
            database,
            entropy,
            turns,
            tuning: FleetTuning::default(),
            list_page: af_core::paging::CEILING,
            system_workspace: None,
        }
    }

    /// Fences the platform system workspace against tenant fleet creation.
    #[must_use]
    pub fn with_system_workspace(mut self, workspace: Option<Uuid7>) -> Self {
        self.system_workspace = workspace;
        self
    }

    pub(crate) fn refuse_system_workspace(&self, workspace: &Uuid7) -> Result<()> {
        check_not_system_workspace(self.system_workspace.as_ref(), workspace)
    }

    /// Serves model lists under the deployment's list page.
    #[must_use]
    pub const fn with_list_page(mut self, ceiling: af_validate::Ceiling) -> Self {
        self.list_page = ceiling;
        self
    }

    /// Runs under the deployment's `[fleet.create]` settings.
    #[must_use]
    pub const fn with_tuning(mut self, tuning: FleetTuning) -> Self {
        self.tuning = tuning;
        self
    }

    fn mint(&self, now: jiff::Timestamp) -> Result<Uuid7> {
        Ok(self.entropy.uuid7(now)?)
    }

    /// Sends Cancel to each runner whose run a commit just marked. A hint: the
    /// durable mark or the missing row refuses the runner's next renewal
    /// either way.
    async fn announce_cancellations(&self, cancelled: Vec<(Uuid7, Uuid7)>) {
        let marked = cancelled
            .into_iter()
            .map(|(runner, run)| afd_turns::view::stop::Marked { runner, run });
        afd_turns::view::stop::announce(&self.turns.streams(), marked).await;
    }
}

const CONTEXT: &str = "create, read or change a fleet";
// Spelled by the lifecycle's own enum, so the fleet row can never name a
// status two ways.
const ACTIVE: &str = afd_state::FleetStatus::Active.as_str();
const ARCHIVED: &str = afd_state::FleetStatus::Archived.as_str();
const INITIAL_VERSION: i64 = 1;

fn etag(id: &Uuid7, version: i64) -> String {
    af_core::etag::versioned(id, version)
}

/// Refuses `fleet` unless `workspace` holds it; locks nothing.
pub(crate) async fn exists(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
) -> Result<()> {
    let found: Option<Uuid7> = sqlx::query_scalar(sql::EXISTS)
        .bind(fleet)
        .bind(workspace)
        .fetch_optional(connection)
        .await
        .map_err(query(CONTEXT))?;
    found.map(drop).ok_or_else(|| ErrorKind::NotFound.into())
}

/// Marks `fleet`'s live runs cancelled on the caller's transaction, answering
/// each `(runner, run)` whose runner still exists to tell after the commit.
async fn cancel_runs(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
) -> Result<Vec<(Uuid7, Uuid7)>> {
    let rows: Vec<(Option<Uuid7>, Uuid7)> = sqlx::query_as(sql::CANCEL_RUNS)
        .bind(fleet)
        .bind(afd_state::sql::RUN_STATUS_ACTIVE)
        .bind(workspace)
        .fetch_all(connection)
        .await
        .map_err(query(CONTEXT))?;
    Ok(rows
        .into_iter()
        .filter_map(|(runner, run)| runner.map(|runner| (runner, run)))
        .collect())
}

fn check_not_system_workspace(system: Option<&Uuid7>, workspace: &Uuid7) -> Result<()> {
    if system == Some(workspace) {
        return Err(ErrorKind::SystemWorkspace.into());
    }
    Ok(())
}

#[cfg(test)]
mod system_workspace_tests {
    use super::*;

    #[test]
    fn refuses_matching_system_workspace() {
        let sys =
            Uuid7::parse("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011").unwrap_or_else(|_| unreachable!());
        let other =
            Uuid7::parse("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1012").unwrap_or_else(|_| unreachable!());
        assert!(check_not_system_workspace(Some(&sys), &sys).err().is_some());
        assert_eq!(
            check_not_system_workspace(Some(&sys), &other).ok(),
            Some(())
        );
        assert_eq!(check_not_system_workspace(None, &sys).ok(), Some(()));
    }
}
