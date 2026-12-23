//! A fleet asking a person to restore access to a restricted workspace app,
//! secret, or MCP server, and the card a person answers it on.

use std::time::Duration;

use af_core::id::Uuid7;
use af_core::timing::DAY;
use afd_api_wire::access::{namespace, resource_type};
use jiff::Timestamp;
use sqlx::Acquire as _;
use tracing::Instrument as _;

use crate::restriction::AccessRestrictions;
use crate::{Result, error};

/// Statement name, for the context a query failure carries.
const CONTEXT_REQUEST: &str = "access_restriction.request_restore";

const EVIDENCE_SERVICE: &str = "service";
const EVIDENCE_NAMESPACE: &str = "namespace";
const EVIDENCE_KIND: &str = "kind";
const EVIDENCE_HOSTS: &str = "hosts";

const EVENT_REQUESTED: &str = "access_restore_requested";
const EVENT_SUPPRESSED: &str = "access_restore_suppressed";

/// How long an access-restore card waits before reads report `timed_out`.
pub const RESTORE_DECISION_WINDOW: Duration = DAY.saturating_mul(RESTORE_DECISION_DAYS);
const RESTORE_DECISION_DAYS: u32 = 30;

/// Which category of workspace resource is being restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    /// A workspace static vault secret (`custom_secret`).
    Secret,
    /// A connected workspace app (`github`, `jira`, `linear`, `zoho`, `slack`, `pushover`).
    App,
    /// An enabled remote workspace MCP server.
    Mcp,
}

impl ResourceKind {
    /// The storage namespace in `fleet.access_restrictions.resource_namespace`.
    #[must_use]
    pub const fn namespace(self) -> &'static str {
        match self {
            Self::Secret | Self::App => namespace::VAULT,
            Self::Mcp => namespace::MCP,
        }
    }

    /// The resource category rendered on the wire and card evidence.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Secret => resource_type::SECRET,
            Self::App => resource_type::APP,
            Self::Mcp => resource_type::MCP,
        }
    }

    fn card(self, name: &str) -> (String, String) {
        match self {
            Self::Secret => (
                format!("restore access to the workspace secret {name}"),
                format!(
                    "lifts the access restriction on {name} so future runs of this fleet can use it again"
                ),
            ),
            Self::App => (
                format!("restore access to {name}"),
                format!(
                    "lifts the access restriction on {name} so future runs of this fleet can use this connected app again"
                ),
            ),
            Self::Mcp => (
                format!("restore access to MCP server {name}"),
                format!(
                    "lifts the access restriction on MCP server {name} so future runs of this fleet can call its tools again"
                ),
            ),
        }
    }
}

/// One restricted workspace resource a fleet asks a person to restore.
#[derive(Debug, Clone, Copy)]
pub struct Wanted<'a> {
    /// The workspace secret name, app name, or MCP server slug.
    pub name: &'a str,
    /// Resource category (derives storage namespace `vault` vs `mcp`).
    pub kind: ResourceKind,
    /// The turn whose run asked: the card carries it, and its answer resumes it.
    pub turn: &'a Uuid7,
    /// The fenced run and call number that raised this card, when supplied.
    pub call: Option<(&'a Uuid7, u64)>,
    /// Canonical destination hosts this secret or connected app signs in to.
    pub hosts: &'a [&'a str],
}

impl Wanted<'_> {
    fn evidence(&self) -> String {
        let mut evidence = serde_json::Map::from_iter([
            (EVIDENCE_SERVICE.to_owned(), self.name.into()),
            (EVIDENCE_NAMESPACE.to_owned(), self.kind.namespace().into()),
            (EVIDENCE_KIND.to_owned(), self.kind.as_str().into()),
        ]);
        if !self.hosts.is_empty() {
            evidence.insert(EVIDENCE_HOSTS.to_owned(), self.hosts.into());
        }
        if let Some((run, number)) = self.call {
            evidence.insert("run_id".to_owned(), run.as_str().into());
            evidence.insert("call_number".to_owned(), number.into());
        }
        serde_json::Value::Object(evidence).to_string()
    }
}

/// What a restore request did, and therefore what the run does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Requested {
    /// A new human restore card was raised; the run ends waiting on Approve or Deny.
    Raised {
        /// The active restriction row id.
        restriction: Uuid7,
        /// The card a person answers.
        gate: Uuid7,
        /// The card's action id.
        action: Uuid7,
    },
    /// A restore card for this restriction is already open, so none was raised.
    Pending {
        /// The active restriction row id.
        restriction: Uuid7,
        /// The open card, or `None` if a concurrent request raised it after we looked.
        gate: Option<Uuid7>,
    },
    /// No active restriction blocks this resource; workspace access already covers it.
    Covered,
}

impl Requested {
    /// The active restriction id when restricted, or `None` when covered.
    #[must_use]
    pub const fn restriction(&self) -> Option<&Uuid7> {
        match self {
            Self::Raised { restriction, .. } | Self::Pending { restriction, .. } => {
                Some(restriction)
            }
            Self::Covered => None,
        }
    }

    /// The open card, when one is known.
    #[must_use]
    pub const fn gate(&self) -> Option<&Uuid7> {
        match self {
            Self::Raised { gate, .. } => Some(gate),
            Self::Pending { gate, .. } => gate.as_ref(),
            Self::Covered => None,
        }
    }
}

impl AccessRestrictions {
    /// Checks whether `wanted` is restricted on `fleet`, raising at most one
    /// open human `access_restore` card when restricted.
    ///
    /// # Errors
    /// Reports a datastore or entropy failure.
    pub async fn request_restore(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        wanted: Wanted<'_>,
        now: Timestamp,
    ) -> Result<Requested> {
        let kind = wanted.kind.as_str();
        async {
            let mut connection = self.database().acquire().await?;
            let mut transaction = connection
                .begin()
                .await
                .map_err(error::query(CONTEXT_REQUEST))?;
            let outcome = self
                .request_restore_on(&mut transaction, workspace, fleet, &wanted, now)
                .await?;
            transaction
                .commit()
                .await
                .map_err(error::query(CONTEXT_REQUEST))?;
            report(&outcome, fleet, &wanted);
            Ok(outcome)
        }
        .instrument(tracing::info_span!("approval.check", kind))
        .await
    }

    fn mint(&self, now: Timestamp) -> Result<Uuid7> {
        Ok(self.entropy().uuid7(now)?)
    }
}

fn report(outcome: &Requested, fleet: &Uuid7, wanted: &Wanted<'_>) {
    let fleet_id = fleet.as_str();
    let kind = wanted.kind.as_str();
    match outcome {
        Requested::Raised { .. } => {
            let (event, message) = (
                &EVENT_REQUESTED,
                format_args!("access restore was requested and a person now owes an answer"),
            );
            tracing::info!(message, event, fleet_id, kind);
        }
        Requested::Pending { .. } => {
            let (event, message) = (
                &EVENT_SUPPRESSED,
                format_args!(
                    "a restore card is already open for this restriction; none was raised"
                ),
            );
            tracing::debug!(message, event, fleet_id, kind);
        }
        Requested::Covered => (),
    }
}

mod ask;

#[cfg(test)]
mod tests;
