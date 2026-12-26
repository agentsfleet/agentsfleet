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
        let enabled_mcp =
            afd_connector::mcp::McpServers::list_enabled_on(connection, &standing.tenant_id)
                .await
                .map_err(query("list enabled organization mcp servers"))?;
        let matched_mcp = enabled_mcp.iter().find(|server| server.slug == name);
        if let Some(server) = matched_mcp
            && let Some(resolved) = self.asked_mcp(connection, standing, name, server).await?
        {
            return Ok(resolved);
        }

        let connectors = self.broker.connectors();
        let workspace_secret = self
            .vault
            .find_on_with_kind(connection, &standing.workspace_id, name)
            .await?;
        let opened = match workspace_secret {
            Some(entry) if entry.kind == Kind::CustomSecret => Some(entry),
            Some(entry) => Some(entry),
            None => {
                self.vault
                    .tenant_load_on_with_kind(connection, &standing.tenant_id, name)
                    .await?
            }
        };
        let Some(opened) = opened else {
            if matched_mcp.is_some() {
                return Ok(Asked {
                    target_name: name.to_owned(),
                    kind: ResourceKind::Mcp,
                    hosts: Vec::new(),
                });
            }
            let connectable = connectors.resolve(name).is_some()
                || Provider::resolve_on(connection, name)
                    .await
                    .map_err(query("read the provider a name asks for"))?
                    .is_some();
            return Err(if connectable {
                FleetRefusal::ProviderNotConnected.into()
            } else {
                FleetRefusal::AccessNameNotFound.into()
            });
        };
        let stored: Value =
            serde_json::from_slice(opened.bytes.expose()).map_err(|_shape| vault_data_invalid())?;
        self.asked_vault(connection, standing, name, opened.kind, &stored)
            .await
    }

    async fn asked_mcp(
        &self,
        connection: &mut PgConnection,
        standing: &Standing,
        name: &str,
        server: &afd_connector::mcp::EnabledMcpServer,
    ) -> Result<Option<Asked>> {
        let mcp_restricted = crate::policy::access::is_restricted_on(
            connection,
            &standing.fleet_id,
            afd_api_wire::access::namespace::MCP,
            name,
        )
        .await?;
        if mcp_restricted {
            return Ok(Some(Asked {
                target_name: name.to_owned(),
                kind: ResourceKind::Mcp,
                hosts: Vec::new(),
            }));
        }
        if let Some(secret_name) = server.secret_name.as_deref()
            && crate::policy::access::is_restricted_on(
                connection,
                &standing.fleet_id,
                afd_api_wire::access::namespace::VAULT,
                secret_name,
            )
            .await?
        {
            return Ok(Some(Asked {
                target_name: secret_name.to_owned(),
                kind: ResourceKind::Secret,
                hosts: Vec::new(),
            }));
        }
        let vault_restricted = crate::policy::access::is_restricted_on(
            connection,
            &standing.fleet_id,
            afd_api_wire::access::namespace::VAULT,
            name,
        )
        .await?;
        Ok((!vault_restricted).then(|| Asked {
            target_name: name.to_owned(),
            kind: ResourceKind::Mcp,
            hosts: Vec::new(),
        }))
    }

    async fn asked_vault(
        &self,
        connection: &mut PgConnection,
        standing: &Standing,
        name: &str,
        kind: Kind,
        stored: &Value,
    ) -> Result<Asked> {
        let connectors = self.broker.connectors();
        match kind {
            Kind::CustomSecret => {
                let host = readable_host(stored)?;
                Ok(Asked {
                    target_name: name.to_owned(),
                    kind: ResourceKind::Secret,
                    hosts: vec![host],
                })
            }
            Kind::Connection => {
                if let Some(connector) = connector::mintable(connectors, stored) {
                    self.require_connected(connection, &standing.tenant_id, name, stored)
                        .await?;
                    let hosts = connector
                        .allowed_hosts()
                        .iter()
                        .map(|host| (*host).to_owned())
                        .collect();
                    Ok(Asked {
                        target_name: name.to_owned(),
                        kind: ResourceKind::App,
                        hosts,
                    })
                } else if Provider::parse(name).is_some() {
                    Ok(Asked {
                        target_name: name.to_owned(),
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
            | Kind::EncryptionKey
            | Kind::McpToken => Err(rejected(DETAIL_CANNOT_SIGN_IN)),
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
