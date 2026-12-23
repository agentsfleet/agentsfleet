//! Resolves what resource `name` names in the workspace before checking
//! `fleet.access_restrictions`:
//! 1. Host-bound static `custom_secret` (`ResourceKind::Secret`, `vault` namespace)
//! 2. Connected workspace app (`github`, `linear`, `jira`, `zoho`, `slack`,
//!    `pushover`, etc.) (`ResourceKind::App`, `vault` namespace)
//! 3. Enabled workspace MCP server slug (`ResourceKind::Mcp`, `mcp` namespace)

use af_core::id::Uuid7;
use afd_approval::ResourceKind;
use afd_connector::Provider;
use afd_credential::secrets::connector;
use afd_vault::Kind;
use serde_json::Value;
use sqlx::PgConnection;

use super::{Asked, readable_host};
use crate::error::{Result, query, rejected, vault_data_invalid};
use crate::run::Runs;
use crate::run::mint::claim::{Claim, claim};
use crate::run::pull::RunService;
use crate::run::refusal::FleetRefusal;
use crate::run::standing::Standing;

const DETAIL_CANNOT_SIGN_IN: &str =
    "this secret cannot sign a fleet in; save a custom_secret with a host or connect an app";

impl RunService {
    pub(super) async fn asked(
        &self,
        connection: &mut PgConnection,
        standing: &Standing,
        name: &str,
    ) -> Result<Asked> {
        let connectors = self.broker.connectors();
        let enabled_mcp =
            afd_connector::mcp::McpServers::list_enabled_on(connection, &standing.workspace_id)
                .await
                .map_err(query("list enabled workspace mcp servers"))?;
        let mcp_matches = enabled_mcp.iter().any(|server| server.slug == name);
        if mcp_matches {
            let mcp_restricted = crate::policy::access::is_restricted_on(
                connection,
                &standing.fleet_id,
                afd_api_wire::access::namespace::MCP,
                name,
            )
            .await?;
            let vault_restricted = !mcp_restricted
                && crate::policy::access::is_restricted_on(
                    connection,
                    &standing.fleet_id,
                    afd_api_wire::access::namespace::VAULT,
                    name,
                )
                .await?;
            if !vault_restricted {
                return Ok(Asked {
                    kind: ResourceKind::Mcp,
                    hosts: Vec::new(),
                });
            }
        }

        let Some(opened) = self
            .vault
            .find_on_with_kind(connection, &standing.workspace_id, name)
            .await?
        else {
            if mcp_matches {
                return Ok(Asked {
                    kind: ResourceKind::Mcp,
                    hosts: Vec::new(),
                });
            }
            return Err(
                if connectors.resolve(name).is_some() || Provider::parse(name).is_some() {
                    FleetRefusal::ProviderNotConnected.into()
                } else {
                    FleetRefusal::AccessNameNotFound.into()
                },
            );
        };
        let stored: Value =
            serde_json::from_slice(opened.bytes.expose()).map_err(|_shape| vault_data_invalid())?;

        match opened.kind {
            Kind::CustomSecret => {
                let host = readable_host(&stored)?;
                Ok(Asked {
                    kind: ResourceKind::Secret,
                    hosts: vec![host],
                })
            }
            Kind::Connection => {
                if let Some(connector) = connector::mintable(connectors, &stored) {
                    self.require_connected(connection, &standing.workspace_id, name, &stored)
                        .await?;
                    let hosts = connector
                        .allowed_hosts()
                        .iter()
                        .map(|host| (*host).to_owned())
                        .collect();
                    Ok(Asked {
                        kind: ResourceKind::App,
                        hosts,
                    })
                } else if Provider::parse(name)
                    .is_some_and(|provider| provider.mcp_resource().is_none())
                {
                    // Daemon-managed workspace apps (e.g. slack, pushover) can
                    // also be restricted per fleet and restored via approval card.
                    // Hosted MCP connections (notion-mcp, sentry-mcp) belong in
                    // the `mcp` namespace when enabled, never `vault` App.
                    Ok(Asked {
                        kind: ResourceKind::App,
                        hosts: Vec::new(),
                    })
                } else {
                    Err(rejected(DETAIL_CANNOT_SIGN_IN))
                }
            }
            Kind::PlatformKey
            | Kind::ProviderKey
            | Kind::CustomEndpoint
            | Kind::WebhookSecret
            | Kind::EncryptionKey => Err(rejected(DETAIL_CANNOT_SIGN_IN)),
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
}
