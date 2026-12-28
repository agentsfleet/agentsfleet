//! The HTTP seam the workspace fleets surface acts through.
//!
//! One trait over what the shared fleet store still answers — list, live set,
//! counters, ingress status and purge — because they are one store and a suite
//! that stubbed them separately would be stubbing an implementation detail.
//! A person's writes (create, rename, status) belong to
//! `afd_fleet_lifecycle::Creations`, never to this seam. Every method
//! takes ALREADY-PARSED values, so no implementation carries a validation arm.

use std::collections::{BTreeMap, BTreeSet};

use af_core::id::Uuid7;
use afd_api_wire::tail::FleetCounters;
use afd_fleet_lifecycle::{After, FleetPage, FleetRow, Result as FleetResult, SecretAccess};
use afd_state::FleetStatus;

/// Everything the workspace fleets routes act through.
///
/// A trait rather than the concrete store for the reason every seam in this
/// module is one: the router suites prove the refusal matrix in FRONT of the
/// verbs, and a matrix that needed a live Postgres to prove would not be
/// proven.
pub trait WorkspaceFleets: Send + Sync + std::fmt::Debug + 'static {
    /// One page of a workspace's fleets, newest first.
    ///
    /// `limit` is the page size the caller is served; the walk fetches one more
    /// than that to decide whether a next page exists.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, and a row this daemon cannot
    /// read — including a status a newer build wrote.
    fn page(
        &self,
        workspace: &Uuid7,
        after: Option<&After>,
        limit: u32,
    ) -> impl Future<Output = FleetResult<FleetPage>> + Send;

    /// The fleet this workspace holds under the saved name `name`, or `None`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, and a row this daemon cannot
    /// read.
    fn named(
        &self,
        workspace: &Uuid7,
        name: &str,
    ) -> impl Future<Output = FleetResult<Option<FleetRow>>> + Send;

    /// Whether this fleet will take new work, without reading what it is.
    ///
    /// `Ok(None)` for a fleet this workspace does not hold, which the caller
    /// renders as 404 — the statement is workspace-scoped, so a fleet somebody
    /// else owns and one that never existed are one answer.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    fn ingress_status(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> impl Future<Output = FleetResult<Option<FleetStatus>>> + Send;

    /// Every fleet this workspace holds, by identifier.
    ///
    /// Read when a wall opens and on each notice that the set or the account's
    /// members may have changed. Whether THIS caller may see them is decided per
    /// request by the ownership layer.
    ///
    /// # Errors
    /// Reports a datastore that would not answer. An empty workspace is an
    /// empty set.
    fn live_set(
        &self,
        workspace: &Uuid7,
    ) -> impl Future<Output = FleetResult<BTreeSet<String>>> + Send;

    /// Every fleet this workspace holds paired with its current activity
    /// counters, read in one statement for a workspace stream's opening
    /// `hello`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer. An empty workspace answers an
    /// empty map.
    fn live_set_with_counters(
        &self,
        workspace: &Uuid7,
    ) -> impl Future<Output = FleetResult<BTreeMap<String, FleetCounters>>> + Send;

    /// Where every fleet of `workspace` in `fleets` stands: the counter
    /// snapshot a `hello` carries so a subscriber is right before its first
    /// frame.
    ///
    /// Asked only when a `hello` is about to go out. Every identifier the
    /// workspace holds answers,
    /// zeros for a fleet that has never run; one it does not hold is absent.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    fn counters(
        &self,
        workspace: &Uuid7,
        fleets: &[String],
    ) -> impl Future<Output = FleetResult<BTreeMap<String, FleetCounters>>> + Send;

    /// Which runnable fleets explicitly restricted each workspace vault secret or app.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    fn secret_restrictions(
        &self,
        workspace: &Uuid7,
    ) -> impl Future<Output = FleetResult<SecretAccess>> + Send;
}

/// The production store answers it directly.
impl WorkspaceFleets for afd_fleet_lifecycle::Fleets {
    fn page(
        &self,
        workspace: &Uuid7,
        after: Option<&After>,
        limit: u32,
    ) -> impl Future<Output = FleetResult<FleetPage>> + Send {
        Self::page(self, workspace, after, limit)
    }

    fn named(
        &self,
        workspace: &Uuid7,
        name: &str,
    ) -> impl Future<Output = FleetResult<Option<FleetRow>>> + Send {
        Self::named(self, workspace, name)
    }

    fn ingress_status(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> impl Future<Output = FleetResult<Option<FleetStatus>>> + Send {
        Self::ingress_status(self, workspace, fleet)
    }

    fn live_set(
        &self,
        workspace: &Uuid7,
    ) -> impl Future<Output = FleetResult<BTreeSet<String>>> + Send {
        Self::live_set(self, workspace)
    }

    fn live_set_with_counters(
        &self,
        workspace: &Uuid7,
    ) -> impl Future<Output = FleetResult<BTreeMap<String, FleetCounters>>> + Send {
        Self::live_set_with_counters(self, workspace)
    }

    fn counters(
        &self,
        workspace: &Uuid7,
        fleets: &[String],
    ) -> impl Future<Output = FleetResult<BTreeMap<String, FleetCounters>>> + Send {
        Self::counters(self, workspace, fleets)
    }

    fn secret_restrictions(
        &self,
        workspace: &Uuid7,
    ) -> impl Future<Output = FleetResult<SecretAccess>> + Send {
        Self::secret_restrictions(self, workspace)
    }
}
