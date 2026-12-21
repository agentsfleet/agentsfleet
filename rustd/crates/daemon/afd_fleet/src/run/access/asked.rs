//! What one access request asks for, checked by stored vault `Kind` and
//! connector `Descriptor.scope` before anything is written.

use af_core::id::Uuid7;
use af_fleet_runtime::config::RepositoryBinding;
use afd_api_wire::grant::grant_type;
use afd_approval::GrantKind;
use afd_credential::secrets::{Scope, connector};
use afd_vault::Kind;
use serde_json::Value;
use sqlx::PgConnection;

use super::{Asked, readable_host};
use crate::error::{Result, rejected, vault_data_invalid};
use crate::policy::approved::Approved;
use crate::run::Runs;
use crate::run::mint::claim::{Claim, claim};
use crate::run::pull::RunService;
use crate::run::refusal::FleetRefusal;
use crate::run::standing::Standing;

const DETAIL_SCOPE_NEEDED: &str =
    "this connector requires a scope naming repositories and read or write";
const DETAIL_SCOPE_UNREAD: &str = "the repository scope must name repositories as owner/name, read or write, and optional base branch(es)";
const DETAIL_SCOPE_REFUSED: &str = "this credential does not accept a scope";
const DETAIL_CANNOT_SIGN_IN: &str =
    "this secret cannot sign a fleet in; save a custom_secret with a host or connect an app";

impl RunService {
    /// The grant's kind, scope, and destination hosts from the vault entry `name`.
    pub(super) async fn asked(
        &self,
        connection: &mut PgConnection,
        standing: &Standing,
        name: &str,
        scope: Option<&serde_json::Map<String, Value>>,
    ) -> Result<Asked> {
        let connectors = self.broker.connectors();
        let Some(opened) = self
            .vault
            .find_on_with_kind(connection, &standing.workspace_id, name)
            .await?
        else {
            return Err(if connectors.resolve(name).is_some() {
                FleetRefusal::ProviderNotConnected.into()
            } else {
                FleetRefusal::AccessNameNotFound.into()
            });
        };
        let stored: Value =
            serde_json::from_slice(opened.bytes.expose()).map_err(|_shape| vault_data_invalid())?;

        match opened.kind {
            Kind::CustomSecret => {
                if scope.is_some() {
                    return Err(rejected(DETAIL_SCOPE_REFUSED));
                }
                let host = readable_host(&stored)?;
                Ok(Asked {
                    kind: GrantKind::Secret,
                    scope: None,
                    connected: true,
                    hosts: vec![host],
                })
            }
            Kind::Connection => {
                let Some(connector) = connector::mintable(connectors, &stored) else {
                    return Err(FleetRefusal::DaemonManagedIntegration.into());
                };
                self.require_connected(connection, &standing.workspace_id, name, &stored)
                    .await?;
                let scope =
                    Self::asked_scope(connection, standing, name, connector.scope(), scope).await?;
                let hosts = connector
                    .allowed_hosts()
                    .iter()
                    .map(|host| (*host).to_owned())
                    .collect();
                Ok(Asked {
                    kind: GrantKind::Integration,
                    scope,
                    connected: true,
                    hosts,
                })
            }
            Kind::PlatformKey
            | Kind::ProviderKey
            | Kind::CustomEndpoint
            | Kind::WebhookSecret
            | Kind::EncryptionKey => Err(rejected(DETAIL_CANNOT_SIGN_IN)),
        }
    }

    async fn asked_scope(
        connection: &mut PgConnection,
        standing: &Standing,
        name: &str,
        expected: Scope,
        scope: Option<&serde_json::Map<String, Value>>,
    ) -> Result<Option<String>> {
        match expected {
            Scope::Repositories => Ok(Some(
                Self::repository_scope(connection, standing, name, scope).await?,
            )),
            Scope::None => {
                if scope.is_some() {
                    Err(rejected(DETAIL_SCOPE_REFUSED))
                } else {
                    Ok(None)
                }
            }
        }
    }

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

    async fn repository_scope(
        connection: &mut PgConnection,
        standing: &Standing,
        name: &str,
        scope: Option<&serde_json::Map<String, Value>>,
    ) -> Result<String> {
        let scope = scope.ok_or_else(|| rejected(DETAIL_SCOPE_NEEDED))?;
        let document = serde_json::to_string(scope).map_err(af_core::json::Unreadable::from)?;
        let asked = RepositoryBinding::parse(&document)
            .map_err(|_refused| rejected(DETAIL_SCOPE_UNREAD))?;
        let approved = Approved::read_on(connection, &standing.fleet_id).await?;
        let approved_binding = approved
            .holds(name, grant_type::INTEGRATION)
            .then(|| approved.repository_binding().ok().flatten())
            .flatten();
        let held = approved_binding.clone().filter(|held| held.covers(&asked));
        let wanted = match (held, approved_binding) {
            (Some(held), _) => held,
            (None, Some(current)) => current.widened(&asked),
            (None, None) => asked,
        };
        let recorded = wanted.recorded();
        Ok(serde_json::to_string(&recorded).map_err(af_core::json::Unreadable::from)?)
    }
}
