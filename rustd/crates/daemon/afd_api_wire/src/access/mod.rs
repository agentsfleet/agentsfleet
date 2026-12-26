//! Fleet effective access, per-fleet access restrictions, and provider-agnostic
//! repository checkout payloads, plus the column vocabularies shared across
//! `afd_approval`, `afd_fleet`, and `afd_api_tenant`.
//!
//! Every fleet inherits its workspace's connected apps, host-bound secrets, and
//! enabled MCP servers by default. `fleet.access_restrictions` holds only explicit
//! per-fleet opt-outs; `fleet.repositories` holds plain checkout configuration.
//!
//! # Field order
//!
//! Structs serialize fields in declaration order, and absent optional values
//! serialize as explicit `null` unless noted.

use std::borrow::Cow;

use af_validate::nul_free;
use af_wire::memory::INDEXED_TEXT_MAX_BYTES;
use garde::Validate;
use serde::{Deserialize, Serialize};

/// The namespaces stored in `fleet.access_restrictions.resource_namespace` and
/// `fleet.approvals.resource_namespace`.
///
/// Apps and secrets share the `vault` namespace because `vault.secrets.key_name`
/// is one namespace per workspace — keying restrictions by `vault` ensures
/// deleting a secret and connecting an app of the same name cannot bypass a
/// restriction. Remote MCP servers live in their own `mcp` slug namespace.
pub mod namespace {
    /// Connected workspace apps and static vault secrets (`vault.secrets.key_name`).
    pub const VAULT: &str = "vault";
    /// Remote workspace MCP servers (`app.mcp_servers.slug`).
    pub const MCP: &str = "mcp";
}

/// The resource categories shown on `GET .../fleets/{fleet_id}/access`.
pub mod resource_type {
    /// A connected workspace app (`github`, `slack`, `jira`, `linear`, `zoho`, `pushover`).
    pub const APP: &str = "app";
    /// A host-bound workspace static secret (`custom_secret`).
    pub const SECRET: &str = "secret";
    /// An enabled remote workspace MCP server.
    pub const MCP: &str = "mcp";
}

/// Effective access status for one workspace resource on a fleet.
pub mod status {
    /// Inherited from the workspace and usable by the fleet's runs.
    pub const ALLOWED: &str = "allowed";
    /// Explicitly blocked on this fleet by a `fleet.access_restrictions` row.
    pub const RESTRICTED: &str = "restricted";
}

/// Supported Git providers for `fleet.repositories.provider`.
pub mod provider {
    /// GitHub (`owner/name`).
    pub const GITHUB: &str = "github";
    /// GitLab (`group/project` or nested subgroup path).
    pub const GITLAB: &str = "gitlab";
}

/// One workspace resource as `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/access`
/// shows it for a fleet.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccessEntry<'a> {
    /// The active restriction row id when restricted, or `null` when allowed.
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub restriction_id: Option<Cow<'a, str>>,
    /// `vault` or `mcp`, from [`namespace`].
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub namespace: Cow<'a, str>,
    /// `app`, `secret`, or `mcp`, from [`resource_type`].
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub resource_type: Cow<'a, str>,
    /// Resource key (`github`, `jira`, `sandbox-secret`, or MCP slug).
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub name: Cow<'a, str>,
    /// Human-friendly display label.
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub label: Cow<'a, str>,
    /// Canonical destination host for a host-bound static secret, or `null`.
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub host: Option<Cow<'a, str>>,
    /// `allowed` or `restricted`, from [`status`].
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub status: Cow<'a, str>,
    /// Open `access_restore` approval gate id when the fleet asked to lift this
    /// restriction, or `null`.
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub pending_gate_id: Option<Cow<'a, str>>,
    /// When the restriction was created, or `null` when allowed.
    #[serde(with = "af_wire::instant::option", default)]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub restricted_at: Option<jiff::Timestamp>,
}

/// `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/access`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccessResponse<'a> {
    /// Every workspace app, host-bound secret, enabled MCP server, and active restriction.
    pub items: Vec<AccessEntry<'a>>,
}

/// Resource namespace accepted on `POST .../access-restrictions`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessNamespace {
    /// Connected workspace apps and static vault secrets (`vault.secrets.key_name`).
    #[default]
    Vault,
    /// Remote workspace MCP servers (`app.mcp_servers.slug`).
    Mcp,
}

impl AccessNamespace {
    /// Stored column spelling (`vault` or `mcp`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vault => namespace::VAULT,
            Self::Mcp => namespace::MCP,
        }
    }
}

/// Supported Git providers accepted on `POST .../repositories`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitProvider {
    /// GitHub (`owner/name`).
    #[default]
    Github,
    /// GitLab (`group/project` or nested subgroup path).
    Gitlab,
}

impl GitProvider {
    /// Stored column spelling (`github` or `gitlab`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Github => provider::GITHUB,
            Self::Gitlab => provider::GITLAB,
        }
    }
}

/// `POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/access-restrictions`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateAccessRestrictionRequest<'a> {
    /// Resource namespace (`vault` or `mcp`). Defaults to `vault` when omitted.
    #[serde(default)]
    #[garde(skip)]
    pub namespace: AccessNamespace,
    /// Workspace resource name (`github`, `sandbox-secret`, MCP slug, etc.).
    // limit: DM12
    #[serde(borrow)]
    #[garde(
        length(bytes, min = 1, max = 128),
        custom(nul_free),
        custom(valid_resource_name)
    )]
    pub name: Cow<'a, str>,
}

/// Response from `POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/access-restrictions`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccessRestrictionResponse<'a> {
    /// The restriction's `UUIDv7` identifier, used to remove it via `DELETE`.
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub id: Cow<'a, str>,
    /// `vault` or `mcp`.
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub namespace: Cow<'a, str>,
    /// The restricted resource name.
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub name: Cow<'a, str>,
    /// When the restriction was recorded.
    #[serde(with = "af_wire::instant")]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub created_at: jiff::Timestamp,
}

/// One configured checkout repository on a fleet.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FleetRepository<'a> {
    /// The repository row's `UUIDv7` identifier.
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub id: Cow<'a, str>,
    /// Git provider (`github`, `gitlab`).
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub provider: Cow<'a, str>,
    /// Qualified repository path (`owner/name` or `group/subgroup/name`).
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub repository: Cow<'a, str>,
    /// Optional base branch checked out on startup, or `null` for the default branch.
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub base_branch: Option<Cow<'a, str>>,
    /// When the repository was attached to the fleet.
    #[serde(with = "af_wire::instant")]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub created_at: jiff::Timestamp,
}

/// `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FleetRepositoriesResponse<'a> {
    /// Configured checkout repositories for this fleet, oldest first.
    pub items: Vec<FleetRepository<'a>>,
}

/// `POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateFleetRepositoryRequest<'a> {
    /// Git provider (`github`, `gitlab`). Defaults to `github` when omitted.
    #[serde(default)]
    #[garde(skip)]
    pub provider: GitProvider,
    /// Qualified repository path (`owner/name` for GitHub, or `group/subgroup/name` for GitLab).
    #[serde(borrow)]
    // limit: DB10
    #[garde(
        length(bytes, min = 3, max = INDEXED_TEXT_MAX_BYTES),
        custom(nul_free),
        custom(valid_repository_for(&self.provider))
    )]
    pub repository: Cow<'a, str>,
    /// Optional base branch to check out.
    #[serde(borrow, default)]
    #[garde(inner(length(bytes, min = 1), custom(nul_free), custom(valid_base_branch)))]
    pub base_branch: Option<Cow<'a, str>>,
}

/// Owned repository specification carried on `POST /v1/workspaces/{workspace_id}/fleets`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct InitialFleetRepository {
    /// Git provider (`github`, `gitlab`). Defaults to `github` when omitted.
    #[serde(default)]
    #[garde(skip)]
    pub provider: GitProvider,
    /// Qualified repository path (`owner/name` for GitHub, or `group/subgroup/name` for GitLab).
    // limit: DB10
    #[garde(
        length(bytes, min = 3, max = INDEXED_TEXT_MAX_BYTES),
        custom(nul_free),
        custom(valid_repository_for(&self.provider))
    )]
    pub repository: String,
    /// Optional base branch to check out (`null` or omitted for repo default).
    #[serde(default)]
    #[garde(inner(length(bytes, min = 1), custom(nul_free), custom(valid_base_branch)))]
    pub base_branch: Option<String>,
}

/// `PATCH /v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories/{repository_id}`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct UpdateFleetRepositoryRequest<'a> {
    /// Replacement base branch to check out, or `null` / empty to use the repository default.
    #[serde(borrow, default)]
    #[garde(inner(custom(nul_free), custom(valid_base_branch)))]
    pub base_branch: Option<Cow<'a, str>>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde custom validator signature requires &()"
)]
fn valid_resource_name(value: &str, (): &()) -> garde::Result {
    if value.trim().is_empty()
        || value
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        Err(garde::Error::new("invalid resource name"))
    } else {
        Ok(())
    }
}

fn valid_repository_for(provider: &GitProvider) -> impl FnOnce(&str, &()) -> garde::Result + '_ {
    move |value: &str, ()| {
        let trimmed = value.trim();
        let valid = match provider {
            GitProvider::Github => trimmed
                .split_once('/')
                .is_some_and(|(owner, name)| is_repo_segment(owner) && is_repo_segment(name)),
            GitProvider::Gitlab => {
                let mut parts = trimmed.split('/');
                let first = parts.next().is_some_and(is_repo_segment);
                let mut count = 0usize;
                let rest_ok = parts.all(|seg| {
                    count += 1;
                    is_repo_segment(seg)
                });
                first && count >= 1 && rest_ok
            }
        };
        if valid {
            Ok(())
        } else {
            Err(garde::Error::new("invalid repository path"))
        }
    }
}

fn is_repo_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde custom validator signature requires &()"
)]
fn valid_base_branch(value: &str, (): &()) -> garde::Result {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let bad_segment = trimmed.split('/').any(|part| {
        part.is_empty()
            || part.len() > af_wire::artifact::NAME_MAX_BYTES
            || part.starts_with('.')
            || part.to_ascii_lowercase().ends_with(".lock")
    });
    let bad = trimmed == "HEAD"
        || trimmed == "@"
        || trimmed.len() > af_wire::durable_task::PATH_MAX_BYTES
        || trimmed.starts_with('-')
        || trimmed.starts_with('/')
        || trimmed.ends_with('/')
        || trimmed.ends_with('.')
        || bad_segment
        || trimmed.contains("..")
        || trimmed.contains("@{")
        || trimmed.contains("//")
        || trimmed.chars().any(|ch| {
            ch.is_control()
                || ch.is_whitespace()
                || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        });
    if bad {
        Err(garde::Error::new("invalid base branch"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
