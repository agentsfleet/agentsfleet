//! Workspace-default and organization-default credential loading for fleet runs.

use std::collections::BTreeSet;

use af_core::error_code;
use af_core::id::Uuid7;
use afd_vault::{SecretName, Vault};
use serde_json::Value;

use super::{Connectors, Declared};
use crate::error::Result;

/// Loads workspace-scoped sign-in secrets (`vault.secrets`) and organization-scoped
/// connected-app / MCP credentials (`vault.tenant_secrets`) for a fleet run.
///
/// Skips rows that vanished concurrently or fail sign-in parsing (logging a
/// warning) so one deleted or corrupt secret never poison-pills every
/// unrestricted fleet in the workspace.
///
/// # Errors
/// Reports datastore or envelope-open failures.
pub async fn declared_workspace_defaults(
    vault: &Vault,
    tenant_id: &Uuid7,
    workspace_id: &Uuid7,
    workspace_names: &[&str],
    tenant_names: &[&str],
    hosted_mcp_allowed: &BTreeSet<&str>,
    connectors: &dyn Connectors,
) -> Result<Declared> {
    let valid_ws: Vec<SecretName> = workspace_names
        .iter()
        .filter_map(|name| SecretName::parse(name).ok())
        .collect();
    let held_ws = vault.load_many_with_kind(workspace_id, &valid_ws).await?;
    let owned_tenant: Vec<String> = tenant_names.iter().map(|s| (*s).to_owned()).collect();
    let held_tenant = vault
        .tenant_load_many_with_kind(tenant_id, &owned_tenant)
        .await?;
    let mut declared = Declared::default();
    for name in workspace_names {
        route_entry(&mut declared, name, held_ws.get(*name), false, connectors);
    }
    for name in tenant_names {
        route_entry(
            &mut declared,
            name,
            held_tenant.get(*name),
            hosted_mcp_allowed.contains(*name),
            connectors,
        );
    }
    Ok(declared)
}

fn route_entry(
    declared: &mut Declared,
    name: &str,
    opened: Option<&afd_vault::OpenedSecret>,
    hosted_mcp: bool,
    connectors: &dyn Connectors,
) {
    let Some(opened) = opened else {
        let (event, error_code, message) = (
            &"workspace_secret_vanished",
            error_code::AGENTSFLEET_CREDENTIAL_MISSING.as_str(),
            format_args!("skipping secret deleted during run assembly"),
        );
        tracing::warn!(message, event, error_code, name);
        return;
    };
    let stored = match serde_json::from_slice::<Value>(opened.bytes.expose()) {
        Ok(stored) => stored,
        Err(err) => {
            let (reason, event, error_code, message) = (
                err.to_string(),
                &"workspace_secret_invalid_json",
                error_code::VAULT_DATA_INVALID.as_str(),
                format_args!("skipping non-JSON secret during run assembly"),
            );
            tracing::warn!(message, event, error_code, name, reason);
            return;
        }
    };
    if let Err(err) = declared.route(name.to_owned(), opened.kind, stored, hosted_mcp, connectors) {
        let (reason, event, error_code, message) = (
            err.to_string(),
            &"workspace_secret_unusable",
            err.code().as_str(),
            format_args!("skipping unusable secret during run assembly"),
        );
        tracing::warn!(message, event, error_code, name, reason);
    }
}
