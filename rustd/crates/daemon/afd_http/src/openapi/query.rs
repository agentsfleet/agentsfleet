//! The query-parameter shapes more than one route reads.
//!
//! Same reason as [`super::path`]: a parameter's name is a literal token the
//! macro will not take a `const` for, so a filter read by three routes was
//! spelled three times. `IntoParams` makes the name a field identifier, which
//! is one declaration and a compile-time rename.
//!
//! Only the SHARED shapes live here. A filter one route reads stays spelled at
//! that route, where it can describe what it means there — a shape lifted for
//! its own sake would be indirection rather than discipline.

use utoipa::IntoParams;

/// A keyset page, as the paginated collections spell it.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Page {
    /// Token from `next_cursor` in the previous response. Omit it for the first page.
    pub cursor: Option<String>,
    /// Number of records to return. The default is 50. Valid values are 1 through 200.
    pub limit: Option<String>,
}

/// A keyset page, as the tenant collections spell it.
///
/// `starting_after` rather than `cursor`, and the two are NOT interchangeable:
/// the tenant surface published this spelling and clients send it.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TenantPage {
    /// Cursor returned as `next_cursor` by the previous page.
    pub starting_after: Option<String>,
    /// How many rows to return.
    pub limit: Option<String>,
}

/// A keyset page, as the operator collections spell it.
///
/// The tenant spelling with the operator's bound: a platform-admin read pages
/// at most a hundred rows, and the sentence says so where the tenant one does
/// not.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OperatorPage {
    /// Use the previous response's `next_cursor` unchanged.
    pub starting_after: Option<String>,
    /// Rows per page (1-100).
    pub limit: Option<String>,
}

/// What a fleet's memory listing is narrowed by, and how it pages.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MemoryFilter {
    /// Free text the entries are searched by.
    pub query: Option<String>,
    /// Keep only the entries in one category.
    pub category: Option<String>,
    /// Cursor returned as `next_cursor` by the previous page.
    pub starting_after: Option<String>,
    /// How many rows to return; a positive integer.
    pub limit: Option<String>,
}

/// What a turn history is narrowed by.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TurnFilter {
    /// Use the returned `next_cursor` unchanged. Cannot be combined with `since`.
    pub cursor: Option<String>,
    /// Glob filter against the row's actor. `*` is a wildcard.
    pub actor: Option<String>,
    /// Lower bound on `created_at`. Accepts Go-style durations (15s/30m/2h/7d) or RFC 3339 timestamps.
    pub since: Option<String>,
    /// How many rows to return, from 1. More than a page holds is refused, and the refusal names the most.
    pub limit: Option<String>,
}

/// What a workspace list is filtered and paged by.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct WorkspaceFilter {
    /// Exact tenant-scoped workspace name.
    pub name: Option<String>,
    /// Cursor returned as `next_cursor` by the previous page.
    pub starting_after: Option<String>,
    /// How many rows to return, from 1. More than a page holds is refused, and the refusal names the most.
    pub limit: Option<String>,
}

/// What `GET /v1/models` is filtered and paged by.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CatalogueFilter {
    /// Exact match on the normalized provider. At most 64 bytes once
    /// normalized; empty after normalization is treated as absent.
    pub provider: Option<String>,
    /// `true` adds the advanced models a picker offers on request.
    ///
    /// The page then lists the ordinary catalogue and the advanced models together. `false`
    /// or absent lists the ordinary catalogue alone. No other spelling is accepted.
    pub advanced: Option<bool>,
    /// Use the previous `next_cursor` unchanged, keeping the same filters and page size.
    pub starting_after: Option<String>,
    /// Rows per page, 1..100. Defaults to 50.
    pub limit: Option<String>,
}

/// The one-time value a connector flow is resumed by.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ConnectorState {
    /// Signed one-time value supplied through the connection URL.
    pub state: String,
}

/// What a provider hands back on the consent redirect.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ConnectorCallback {
    /// Authorization code supplied by the provider when required.
    pub code: Option<String>,
    /// Installation identifier supplied by providers such as GitHub.
    pub installation_id: Option<String>,
    /// Provider data-center location supplied by multi-region providers such as Zoho.
    pub location: Option<String>,
    /// Set to `"1"` or `"true"` when a subscription provider signals an unsubscribe return.
    pub pushover_unsubscribed: Option<String>,
}

/// The fence a run-addressed read or delete carries, having no body.
#[derive(Debug, Clone, Copy, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Fence {
    /// Attempt token returned with the run. Replaced assignments are refused.
    pub fencing_token: u64,
}

/// One schedule's runs, newest first, as a keyset page under the run's fence.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ScheduleRunsPage {
    /// Attempt token returned with the run. Replaced assignments are refused.
    pub fencing_token: u64,
    /// The `next_cursor` of the previous page. Omit it for the first page.
    pub starting_after: Option<String>,
    /// Number of runs to return. The default is 50. Valid values are 1 through 100.
    pub limit: Option<String>,
}

/// Optional workspace selector for multi-organization callers on `/v1/tenants/me/*` routes.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OptionalWorkspace {
    /// Optional workspace `UUIDv7` selecting which organization's resources to target.
    pub workspace_id: Option<String>,
}

/// Query parameters for `GET /v1/tenants/me/connectors/github/repositories`.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct GithubRepositories {
    /// Optional case-insensitive substring filter over `owner/name`.
    pub q: Option<String>,
    /// Opaque pagination cursor returned as `next_cursor` by the previous page.
    pub cursor: Option<String>,
    /// Optional workspace `UUIDv7` selecting which organization's GitHub connection to target.
    pub workspace_id: Option<String>,
}

/// Query parameters for `GET /v1/tenants/me/connectors/github/repositories/{owner}/{name}/branches`.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct GithubBranches {
    /// Opaque pagination cursor returned as `next_cursor` by the previous page.
    pub cursor: Option<String>,
    /// Optional workspace `UUIDv7` selecting which organization's GitHub connection to target.
    pub workspace_id: Option<String>,
}
