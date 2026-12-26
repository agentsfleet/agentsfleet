//! Effective per-fleet access listing (`GET .../fleets/{fleet_id}/access`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use afd_api_wire::access::{AccessEntry, AccessResponse, namespace, resource_type, status};
use afd_approval::RestrictionRow;
use afd_connector::mcp::McpServerRecord;
use afd_connector::{App, Catalogued, Provider};
use afd_credential::secrets::{Connectors as _, Registry};
use afd_vault::{Kind, SecretSummary};
use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};

use super::fleet_not_found;
use crate::auth::WorkspaceContext;
use crate::handler::Refusal;
use crate::handler::fleet::detail::{FleetPath, parse_fleet_id};
use crate::services::{
    FleetAccess as _, TenantPlane, WorkspaceConnectors as _, WorkspaceSecrets as _,
};

const EVENT_LIST: &str = "access_list_failed";

/// `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/access`.
///
/// Merges workspace-connected apps, host-bound static secrets, and enabled MCP
/// servers with this fleet's active `fleet.access_restrictions` rows. Any
/// active restriction whose backing workspace resource is currently
/// disconnected or disabled is still returned so operators can inspect and lift
/// it.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/access",
    tag = afd_http::openapi::tag::ACCESS,
    operation_id = "list_fleet_access",
    summary = "List effective workspace access for a fleet",
    description = concat!(
        "Returns all workspace connected apps, host-bound secrets, and enabled MCP servers ",
        "available to this fleet by default, along with any explicit per-fleet restrictions ",
        "and open access-restore approval cards. Requires `access:read`.",
    ),
    params(afd_http::openapi::path::Fleet),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = AccessResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let restrictions = services
        .access()
        .list_restrictions(&owned.workspace, &fleet)
        .await
        .map_err(Refusal::at(EVENT_LIST))?
        .ok_or_else(fleet_not_found)?;
    let vault_entries = services
        .secrets()
        .list(&owned.workspace)
        .await
        .map_err(Refusal::at(EVENT_LIST))?;
    let catalogue = services
        .connectors()
        .catalogue(services.platform_admin_workspace(), &owned.tenant)
        .await
        .map_err(Refusal::at(EVENT_LIST))?;
    let mcp_servers = services
        .connectors()
        .mcp()
        .list(&owned.tenant)
        .await
        .map_err(Refusal::at(EVENT_LIST))?;

    let items = merge_entries(&vault_entries, &catalogue, &mcp_servers, &restrictions);
    Ok(Json(AccessResponse { items }).into_response())
}

fn merge_entries(
    vault_entries: &[SecretSummary],
    catalogue: &[Catalogued],
    mcp_servers: &[McpServerRecord],
    restrictions: &[RestrictionRow],
) -> Vec<AccessEntry<'static>> {
    let apps: Vec<&'static App> = catalogue.iter().map(|row| row.app).collect();
    let mut by_key: HashMap<(&str, &str), &RestrictionRow> = restrictions
        .iter()
        .map(|row| {
            (
                (row.resource_namespace.as_str(), row.resource_name.as_str()),
                row,
            )
        })
        .collect();
    let vault_restrictions: HashMap<&str, &RestrictionRow> = restrictions
        .iter()
        .filter(|row| row.resource_namespace == namespace::VAULT)
        .map(|row| (row.resource_name.as_str(), row))
        .collect();
    let mut items: Vec<AccessEntry<'static>> = Vec::new();

    append_connected_apps(catalogue, &mut by_key, &mut items);
    append_workspace_secrets(vault_entries, &mut by_key, &mut items);
    append_mcp_entries(mcp_servers, &vault_restrictions, &mut by_key, &mut items);
    append_unmatched_restrictions(by_key.into_values(), &apps, &mut items);

    items.sort_by(|a, b| {
        a.resource_type
            .cmp(&b.resource_type)
            .then_with(|| a.name.cmp(&b.name))
    });
    items
}

/// What a person sees the app `id` called, or the id itself for one no row
/// lists.
fn app_name<'a>(apps: &[&'a App], id: &'a str) -> &'a str {
    apps.iter()
        .find(|app| app.id == id)
        .map_or(id, |app| app.name.as_str())
}

fn append_connected_apps<'a>(
    catalogue: &'a [Catalogued],
    by_key: &mut HashMap<(&'a str, &'a str), &'a RestrictionRow>,
    items: &mut Vec<AccessEntry<'static>>,
) {
    for row in catalogue {
        if !row.connected {
            continue;
        }
        let id = row.app.id.as_str();
        // An app reached over an MCP server is listed by that server.
        if Provider::parse(id).is_none() {
            continue;
        }
        let key = (namespace::VAULT, id);
        let host = Registry::SHIPPED
            .resolve(id)
            .and_then(|c| c.allowed_hosts().first().copied())
            .map(|h| Cow::Owned(h.to_owned()));
        let restriction = by_key.remove(&key);
        items.push(build_entry(
            namespace::VAULT,
            resource_type::APP,
            id,
            row.app.name.as_str(),
            host,
            restriction,
        ));
    }
}

fn append_workspace_secrets<'a>(
    vault_entries: &'a [SecretSummary],
    by_key: &mut HashMap<(&'a str, &'a str), &'a RestrictionRow>,
    items: &mut Vec<AccessEntry<'static>>,
) {
    for entry in vault_entries {
        if entry.kind() != Some(Kind::CustomSecret) {
            continue;
        }
        let Some(host) = entry.host() else {
            continue;
        };
        let key = (namespace::VAULT, entry.name.as_str());
        let restriction = by_key.remove(&key);
        items.push(build_entry(
            namespace::VAULT,
            resource_type::SECRET,
            &entry.name,
            &entry.name,
            Some(Cow::Owned(host.to_owned())),
            restriction,
        ));
    }
}

fn append_mcp_entries<'a>(
    mcp_servers: &'a [McpServerRecord],
    vault_restrictions: &HashMap<&'a str, &'a RestrictionRow>,
    by_key: &mut HashMap<(&'a str, &'a str), &'a RestrictionRow>,
    items: &mut Vec<AccessEntry<'static>>,
) {
    for server in mcp_servers {
        if !server.enabled {
            continue;
        }
        let key = (namespace::MCP, server.slug.as_str());
        let direct = by_key.remove(&key);
        let restriction = direct.or_else(|| {
            let secret_name = server.secret_name.as_deref()?;
            by_key
                .remove(&(namespace::VAULT, secret_name))
                .or_else(|| vault_restrictions.get(secret_name).copied())
        });
        let label = if server.display_name.is_empty() {
            server.slug.as_str()
        } else {
            server.display_name.as_str()
        };
        items.push(build_entry(
            namespace::MCP,
            resource_type::MCP,
            &server.slug,
            label,
            None,
            restriction,
        ));
    }
}

/// Appends active restrictions whose backing workspace resource is disconnected
/// or disabled so pre-emptive or stale restrictions remain visible and liftable.
fn append_unmatched_restrictions<'a>(
    unmatched: impl IntoIterator<Item = &'a RestrictionRow>,
    apps: &[&'static App],
    items: &mut Vec<AccessEntry<'static>>,
) {
    for row in unmatched {
        let name = row.resource_name.as_str();
        let is_app = Provider::parse(name).is_some() || apps.iter().any(|app| app.id == name);
        let (ns, kind, label) = if row.resource_namespace == namespace::MCP {
            (namespace::MCP, resource_type::MCP, name)
        } else if is_app {
            (namespace::VAULT, resource_type::APP, app_name(apps, name))
        } else {
            (namespace::VAULT, resource_type::SECRET, name)
        };
        items.push(build_entry(
            ns,
            kind,
            &row.resource_name,
            label,
            None,
            Some(row),
        ));
    }
}

fn build_entry(
    resource_namespace: &'static str,
    kind: &'static str,
    name: &str,
    label: &str,
    host: Option<Cow<'static, str>>,
    restriction: Option<&RestrictionRow>,
) -> AccessEntry<'static> {
    match restriction {
        Some(row) => AccessEntry {
            restriction_id: Some(Cow::Owned(row.id.clone())),
            namespace: Cow::Borrowed(resource_namespace),
            resource_type: Cow::Borrowed(kind),
            name: Cow::Owned(name.to_owned()),
            label: Cow::Owned(label.to_owned()),
            host,
            status: Cow::Borrowed(status::RESTRICTED),
            pending_gate_id: row.pending_gate_id.clone().map(Cow::Owned),
            restricted_at: Some(row.created_at),
        },
        None => AccessEntry {
            restriction_id: None,
            namespace: Cow::Borrowed(resource_namespace),
            resource_type: Cow::Borrowed(kind),
            name: Cow::Owned(name.to_owned()),
            label: Cow::Owned(label.to_owned()),
            host,
            status: Cow::Borrowed(status::ALLOWED),
            pending_gate_id: None,
            restricted_at: None,
        },
    }
}

#[cfg(test)]
#[path = "list_tests.rs"]
mod tests;
