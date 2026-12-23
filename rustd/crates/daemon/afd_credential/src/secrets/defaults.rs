//! Workspace-default credential loading for fleet runs.

use std::collections::BTreeSet;

use af_core::error_code;
use af_core::id::Uuid7;
use afd_vault::{SecretName, Vault};
use serde_json::Value;

use super::{Connectors, Declared};
use crate::error::Result;

/// Loads workspace-default credentials for a fleet run.
///
/// Skips rows that vanished concurrently or fail sign-in parsing (logging a
/// warning) so one deleted or corrupt secret never poison-pills every
/// unrestricted fleet in the workspace.
///
/// # Errors
/// Reports datastore or envelope-open failures.
pub async fn declared_workspace_defaults(
    vault: &Vault,
    workspace_id: &Uuid7,
    names: &[&str],
    hosted_mcp_allowed: &BTreeSet<&str>,
    connectors: &dyn Connectors,
) -> Result<Declared> {
    let valid: Vec<SecretName> = names
        .iter()
        .filter_map(|name| SecretName::parse(name).ok())
        .collect();
    let held = vault.load_many_with_kind(workspace_id, &valid).await?;
    let mut declared = Declared::default();
    for name in names {
        route_workspace_entry(
            &mut declared,
            name,
            held.get(*name),
            hosted_mcp_allowed.contains(*name),
            connectors,
        );
    }
    Ok(declared)
}

fn route_workspace_entry(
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
            format_args!("skipping workspace secret deleted during run assembly"),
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
                format_args!("skipping non-JSON workspace secret during run assembly"),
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
            format_args!("skipping unusable workspace secret during run assembly"),
        );
        tracing::warn!(message, event, error_code, name, reason);
    }
}
