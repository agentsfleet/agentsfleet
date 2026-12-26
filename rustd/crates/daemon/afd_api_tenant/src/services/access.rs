//! HTTP seams for per-fleet access restrictions and configured checkout repositories.

use af_core::id::Uuid7;
use afd_approval::{
    AccessRestrictions, AddRepositoryOutcome, FleetRepositories as FleetRepositoriesStore, Inbox,
    RemoveRepositoryOutcome, RepositoryRow, RestoreOutcome, RestrictOutcome, RestrictionRow,
    Result as ApprovalResult, UpdateRepositoryOutcome,
};
use jiff::Timestamp;

/// Everything the fleet access & restriction routes act through.
pub trait FleetAccess: Send + Sync + std::fmt::Debug + 'static {
    /// Lists active restrictions on `fleet`, newest first.
    /// `Ok(None)` when `workspace` holds no fleet by that id.
    ///
    /// # Errors
    /// Reports a datastore failure.
    fn list_restrictions(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> impl Future<Output = ApprovalResult<Option<Vec<RestrictionRow>>>> + Send;

    /// Restricts `(namespace, name)` on `fleet` (idempotent).
    ///
    /// # Errors
    /// Reports a datastore or entropy failure.
    fn restrict(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        namespace: &str,
        name: &str,
        now: Timestamp,
    ) -> impl Future<Output = ApprovalResult<RestrictOutcome>> + Send;

    /// Removes `restriction` on `fleet`, atomically resolving any open
    /// `access_restore` card as approved and resuming its waiting turn.
    ///
    /// # Errors
    /// Reports a datastore or continuation failure.
    fn restore(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        restriction: &Uuid7,
        by: &str,
    ) -> impl Future<Output = ApprovalResult<RestoreOutcome>> + Send;
}

/// Concrete production implementation pairing [`AccessRestrictions`] with [`Inbox`]
/// so deleting a restriction atomically resolves any open restore card.
#[derive(Debug, Clone)]
pub struct FleetAccessStore {
    restrictions: AccessRestrictions,
    inbox: Inbox,
}

impl FleetAccessStore {
    /// Wraps `restrictions` and `inbox`.
    #[must_use]
    pub const fn new(restrictions: AccessRestrictions, inbox: Inbox) -> Self {
        Self {
            restrictions,
            inbox,
        }
    }
}

impl FleetAccess for FleetAccessStore {
    fn list_restrictions(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> impl Future<Output = ApprovalResult<Option<Vec<RestrictionRow>>>> + Send {
        self.restrictions.list(workspace, fleet)
    }

    fn restrict(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        namespace: &str,
        name: &str,
        now: Timestamp,
    ) -> impl Future<Output = ApprovalResult<RestrictOutcome>> + Send {
        self.restrictions
            .restrict(workspace, fleet, namespace, name, now)
    }

    fn restore(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        restriction: &Uuid7,
        by: &str,
    ) -> impl Future<Output = ApprovalResult<RestoreOutcome>> + Send {
        self.restrictions
            .restore(workspace, fleet, restriction, by, &self.inbox)
    }
}

/// Everything the fleet checkout repository routes act through.
pub trait FleetRepositories: Send + Sync + std::fmt::Debug + 'static {
    /// Lists configured checkout repositories for `fleet`, oldest first.
    /// `Ok(None)` when `workspace` holds no fleet by that id.
    ///
    /// # Errors
    /// Reports a datastore failure.
    fn list_repositories(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> impl Future<Output = ApprovalResult<Option<Vec<RepositoryRow>>>> + Send;

    /// Configures or replaces `(provider, repository)` on `fleet`.
    ///
    /// # Errors
    /// Reports a datastore or entropy failure.
    fn add_repository(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        provider: &str,
        repository: &str,
        base_branch: Option<&str>,
        now: Timestamp,
    ) -> impl Future<Output = ApprovalResult<AddRepositoryOutcome>> + Send;

    /// Updates `base_branch` on one configured repository row in place.
    ///
    /// # Errors
    /// Reports a datastore failure.
    fn update_repository(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        repository_id: &Uuid7,
        base_branch: Option<&str>,
    ) -> impl Future<Output = ApprovalResult<UpdateRepositoryOutcome>> + Send;

    /// Removes one repository row by id.
    ///
    /// # Errors
    /// Reports a datastore failure.
    fn remove_repository(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        repository_id: &Uuid7,
    ) -> impl Future<Output = ApprovalResult<RemoveRepositoryOutcome>> + Send;
}

impl FleetRepositories for FleetRepositoriesStore {
    fn list_repositories(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> impl Future<Output = ApprovalResult<Option<Vec<RepositoryRow>>>> + Send {
        Self::list(self, workspace, fleet)
    }

    fn add_repository(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        provider: &str,
        repository: &str,
        base_branch: Option<&str>,
        now: Timestamp,
    ) -> impl Future<Output = ApprovalResult<AddRepositoryOutcome>> + Send {
        Self::add(
            self,
            workspace,
            fleet,
            provider,
            repository,
            base_branch,
            now,
        )
    }

    fn update_repository(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        repository_id: &Uuid7,
        base_branch: Option<&str>,
    ) -> impl Future<Output = ApprovalResult<UpdateRepositoryOutcome>> + Send {
        Self::update(self, workspace, fleet, repository_id, base_branch)
    }

    fn remove_repository(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        repository_id: &Uuid7,
    ) -> impl Future<Output = ApprovalResult<RemoveRepositoryOutcome>> + Send {
        Self::remove(self, workspace, fleet, repository_id)
    }
}
