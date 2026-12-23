//! A run asking a human to restore access to a restricted workspace app,
//! secret, or MCP server.
//!
//! Workspace apps, host-bound secrets, and enabled MCP servers are available
//! automatically without cards. Calling `request_access(name)` on an
//! unrestricted resource answers `Requested::Covered` immediately; calling it
//! on a restricted resource raises at most one human `access_restore` approval
//! card and ends the run waiting.

use af_core::id::Uuid7;
use af_secrets::FIELD_HOST;
use af_wire::access_verb::AccessRequest;
use afd_approval::{Requested, ResourceKind, Wanted};
use jiff::Timestamp;
use serde_json::Value;
use sqlx::PgConnection;

use crate::error::{Result, query, rejected};
use crate::run::pull::RunService;
use crate::run::standing::Standing;

mod asked;

/// Whether a workspace connected a provider's account.
///
/// `$1` workspace, `$2` provider.
pub(crate) const PROVIDER_CONNECTED: &str = include_str!("provider_connected.sql");

/// Why a secret without a host cannot be asked for as an HTTP sign-in.
pub(crate) const DETAIL_HOST_MISSING: &str = "this secret has no host and cannot sign in to HTTP requests; save it again with its host using `agentsfleet secrets update NAME --host <host> --data ...`";

/// Why a secret's host field was rejected.
const DETAIL_HOST_UNREAD: &str = "the secret's host field names no host a request could reach";

/// What an access-restore request did.
#[derive(Debug)]
pub struct AccessAsked {
    /// The fleet the run runs.
    pub fleet: Uuid7,
    /// What the request did: raised a card, found one open, or already covered.
    pub requested: Requested,
    /// Resource category (`secret`, `app`, or `mcp`).
    pub kind: ResourceKind,
}

/// What one request names, once verified against workspace state.
struct Asked {
    /// Resource name in `fleet.access_restrictions` (usually the requested name,
    /// or the backing `secret_name` when an enabled MCP server is vault-restricted).
    target_name: String,
    kind: ResourceKind,
    /// Canonical destination hosts this secret or connected app signs in to.
    hosts: Vec<String>,
}

impl RunService {
    /// Checks `request.name` against workspace state and `fleet.access_restrictions`:
    /// - Unrestricted -> `Requested::Covered` (no card).
    /// - Restricted -> raises (or finds open) one `access_restore` human card.
    ///
    /// # Errors
    /// Refuses an unknown/stale run, a nonexistent secret/app/MCP slug, a
    /// disconnected provider, or a host-less static secret.
    pub async fn request_access(
        &self,
        runner_id: &Uuid7,
        run_id: Uuid7,
        request: &garde::Valid<AccessRequest<'_>>,
        now: Timestamp,
    ) -> Result<AccessAsked> {
        let standing = self
            .standing(runner_id, run_id, request.fencing_token)
            .await?;
        let name = request.name.as_ref();
        let asked = self.resolve_access_target(&standing, name).await?;
        let host_refs: Vec<&str> = asked.hosts.iter().map(String::as_str).collect();
        let requested = self
            .restrictions
            .request_restore(
                &standing.workspace_id,
                &standing.fleet_id,
                Wanted {
                    name: &asked.target_name,
                    kind: asked.kind,
                    turn: &standing.turn_id,
                    call: request.call_number.map(|number| (&standing.run_id, number)),
                    hosts: &host_refs,
                },
                now,
            )
            .await?;
        Ok(AccessAsked {
            fleet: standing.fleet_id,
            requested,
            kind: asked.kind,
        })
    }

    async fn resolve_access_target(&self, standing: &Standing, name: &str) -> Result<Asked> {
        let mut connection = self.runs.pool().acquire().await?;
        self.asked(&mut connection, standing, name).await
    }
}

/// Requires a static `custom_secret` to carry a reachable canonical `host`.
fn readable_host(stored: &Value) -> Result<String> {
    let Some(raw) = stored.get(FIELD_HOST) else {
        return Err(rejected(DETAIL_HOST_MISSING));
    };
    raw.as_str()
        .and_then(af_egress::canonical_host)
        .ok_or_else(|| rejected(DETAIL_HOST_UNREAD))
}

/// Whether `workspace` connected `provider`, on the caller's connection.
///
/// # Errors
/// Reports a datastore failure.
pub(crate) async fn provider_connected(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    provider: &str,
) -> Result<bool> {
    sqlx::query_scalar(PROVIDER_CONNECTED)
        .bind(workspace)
        .bind(provider)
        .fetch_one(connection)
        .await
        .map_err(query("read whether the workspace connected a provider"))
}

#[cfg(test)]
mod tests;
