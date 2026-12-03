//! What one access request asks for, checked before anything is written, so
//! a refused name or scope leaves no grant and raises no card.

use af_core::id::Uuid7;
use af_fleet_runtime::config::RepositoryBinding;
use afd_api_wire::grant::grant_type;
use afd_approval::GrantKind;
use afd_credential::secrets::connector;
use afd_gate::policy::approved::Approved;
use serde_json::Value;
use sqlx::PgConnection;

use super::{Asked, readable_host};
use crate::error::{Result, rejected, vault_data_invalid};
use crate::run::Runs;
use crate::run::mint::claim::{Claim, claim};
use crate::run::pull::RunService;
use crate::run::refusal::FleetRefusal;
use crate::run::standing::Standing;

/// The connector whose grant takes a repository scope.
const GITHUB: &str = "github";

/// Why a request's scope was refused.
const DETAIL_SCOPE_NEEDED: &str = "a GitHub request names its repositories and read or write";
/// See [`DETAIL_SCOPE_NEEDED`].
const DETAIL_SCOPE_UNREAD: &str = "the GitHub scope must name repositories as owner/name, read or write, and optional base branch(es)";
/// See [`DETAIL_SCOPE_NEEDED`].
const DETAIL_SCOPE_REFUSED: &str = "only a GitHub request takes a scope";

impl RunService {
    /// The grant's kind and the scope to ask for, from the vault entry `name`.
    pub(super) async fn asked(
        &self,
        connection: &mut PgConnection,
        standing: &Standing,
        name: &str,
        scope: Option<&serde_json::Map<String, Value>>,
    ) -> Result<Asked> {
        let connectors = self.broker.connectors();
        let Some(held) = self
            .vault
            .find_on(connection, &standing.workspace_id, name)
            .await?
        else {
            // A connector's name the vault does not hold is an integration
            // nobody connected; any other name is a secret nobody stored.
            return Err(if connectors.resolve(name).is_some() {
                FleetRefusal::ProviderNotConnected.into()
            } else {
                FleetRefusal::AccessNameNotFound.into()
            });
        };
        let stored: Value =
            serde_json::from_slice(held.expose()).map_err(|_shape| vault_data_invalid())?;
        if connector::mintable(connectors, &stored).is_none() {
            if scope.is_some() {
                return Err(rejected(DETAIL_SCOPE_REFUSED));
            }
            readable_host(&stored)?;
            return Ok(Asked {
                kind: GrantKind::Secret,
                scope: None,
                connected: false,
            });
        }
        self.require_connected(connection, &standing.workspace_id, name, &stored)
            .await?;
        let scope = if name == GITHUB {
            Some(Self::github_scope(connection, standing, scope).await?)
        } else if scope.is_some() {
            return Err(rejected(DETAIL_SCOPE_REFUSED));
        } else {
            None
        };
        Ok(Asked {
            kind: GrantKind::Integration,
            scope,
            connected: true,
        })
    }

    /// Refuses an on-demand handle whose installation the workspace never
    /// connected, or one filed under another connector's name.
    async fn require_connected(
        &self,
        connection: &mut PgConnection,
        workspace: &Uuid7,
        name: &str,
        stored: &Value,
    ) -> Result<()> {
        let connected = match claim(self.broker.connectors(), name, stored) {
            Ok(Claim::Unowned) => true,
            Ok(Claim::Installation { provider, id }) => {
                Runs::install_held_on(connection, workspace, provider.id(), &id.to_string()).await?
            }
            Err(_unusable) => false,
        };
        if connected {
            Ok(())
        } else {
            Err(FleetRefusal::ProviderNotConnected.into())
        }
    }

    /// The GitHub scope to ask for, as a grant records it: the approved one
    /// when it already covers the request, so the request raises no card, and
    /// the requested one otherwise.
    async fn github_scope(
        connection: &mut PgConnection,
        standing: &Standing,
        scope: Option<&serde_json::Map<String, Value>>,
    ) -> Result<String> {
        let scope = scope.ok_or_else(|| rejected(DETAIL_SCOPE_NEEDED))?;
        let document = serde_json::to_string(scope).map_err(af_core::json::Unreadable::from)?;
        let asked = RepositoryBinding::parse(&document)
            .map_err(|_refused| rejected(DETAIL_SCOPE_UNREAD))?;
        let approved = Approved::read_on(connection, &standing.fleet_id).await?;
        let approved_binding = approved
            .holds(GITHUB, grant_type::INTEGRATION)
            .then(|| approved.repository_binding().ok().flatten())
            .flatten();
        let held = approved_binding.clone().filter(|held| held.covers(&asked));
        // Asked beyond what is held: ask for both, so an approval widens the
        // grant and never narrows it.
        let wanted = match (held, approved_binding) {
            (Some(held), _) => held,
            (None, Some(current)) => current.widened(&asked),
            (None, None) => asked,
        };
        let recorded = wanted.recorded();
        Ok(serde_json::to_string(&recorded).map_err(af_core::json::Unreadable::from)?)
    }
}
