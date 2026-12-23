//! The path-parameter shapes the route templates address resources by.
//!
//! # Why these are types and not literals at each annotation
//!
//! `#[utoipa::path(params(…))]` takes a parameter's NAME as a literal token — a
//! `const` is refused by the macro — so twelve routes under
//! `/v1/workspaces/{workspace_id}` spelled that name twelve times, and eleven
//! more spelled it beside `{fleet_id}`. Repeated literals across call sites are
//! what drifts (RULE UFS), and here the drift would be silent: a parameter
//! documented under a name the template does not carry describes a route
//! nobody can call.
//!
//! `IntoParams` moves the name from a literal to a FIELD IDENTIFIER, so each
//! shape is declared once and every route addressed that way refers to it.
//! Renaming a parameter becomes a compile-time rename rather than a search.
//!
//! # These describe the template, not the handler
//!
//! A handler extracts what it needs and no more; the template is what a caller
//! must fill in. So the shapes here mirror [`crate::route::RouteMeta::template`]
//! — that is what the coverage gate compares against, and what a reader of the
//! document has to satisfy.

use utoipa::IntoParams;

/// A resource addressed by its own identifier.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Id {
    /// Resource identifier (version 7 universally unique identifier, or UUID).
    pub id: String,
}

/// Anything under one workspace.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Workspace {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
}

/// Anything under one fleet inside one workspace.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Fleet {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// Fleet identifier (version 7 universally unique identifier, or UUID).
    pub fleet_id: String,
}

/// A fleet addressed without its workspace — the signed-delivery surface.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct FleetOnly {
    /// Fleet identifier (version 7 universally unique identifier, or UUID).
    pub fleet_id: String,
}

/// One webhook source of a fleet addressed without its workspace.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct FleetSource {
    /// Fleet identifier (version 7 universally unique identifier, or UUID).
    pub fleet_id: String,
    /// The `source` of the fleet's webhook trigger, such as `linear`.
    pub source: String,
}

/// One third-party provider.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Provider {
    /// Provider identifier, such as `slack` or `github`.
    pub provider: String,
}

/// One provider's connection inside one workspace.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct WorkspaceProvider {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// Provider identifier, such as `slack` or `github`.
    pub provider: String,
}

/// One remote HTTP MCP server inside one workspace.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct WorkspaceMcpServer {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// MCP server identifier (version 7 universally unique identifier, or UUID).
    pub server_id: String,
}

/// An opaque provider-issued API key identifier (for example `ak_...`).
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct ApiKeyId {
    /// Opaque provider API key identifier (such as `ak_...`).
    pub id: String,
}

/// One invite into an account.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Invite {
    /// Invite identifier (version 7 universally unique identifier, or UUID).
    pub invite_id: String,
}

/// One person in an account.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Member {
    /// Member's user identifier (version 7 universally unique identifier, or UUID).
    pub user_id: String,
}

/// One runner, as an operator addresses it.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Runner {
    /// Runner identifier (version 7 universally unique identifier, or UUID).
    pub runner_id: String,
}

/// One run a runner holds.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Run {
    /// Run identifier (version 7 universally unique identifier, or UUID).
    pub run_id: String,
}

/// One schedule of the fleet a held run runs.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct RunSchedule {
    /// Run identifier (version 7 universally unique identifier, or UUID).
    pub run_id: String,
    /// Schedule identifier (version 7 universally unique identifier, or UUID).
    pub schedule_id: String,
}

/// One armed timer of the fleet a held run runs.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct RunTimer {
    /// Run identifier (version 7 universally unique identifier, or UUID).
    pub run_id: String,
    /// Timer identifier (version 7 universally unique identifier, or UUID).
    pub timer_id: String,
}

/// One cross-turn asynchronous subagent lane beneath a held run's conversation tree.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct RunSubagent {
    /// Run identifier (version 7 universally unique identifier, or UUID).
    pub run_id: String,
    /// Subagent lane identifier (version 7 universally unique identifier, or UUID).
    pub child_id: String,
}

/// One hosted schedule.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Schedule {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// Fleet identifier (version 7 universally unique identifier, or UUID).
    pub fleet_id: String,
    /// Schedule identifier (version 7 universally unique identifier, or UUID).
    pub schedule_id: String,
}

/// One turn in a fleet's history.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Turn {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// Fleet identifier (version 7 universally unique identifier, or UUID).
    pub fleet_id: String,
    /// Turn identifier (version 7 universally unique identifier, or UUID).
    pub turn_id: String,
}

/// One item of one turn: a tool call.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Item {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// Fleet identifier (version 7 universally unique identifier, or UUID).
    pub fleet_id: String,
    /// Turn identifier (version 7 universally unique identifier, or UUID).
    pub turn_id: String,
    /// Tool call identifier from the activity stream, in `{fence}:{n}` format. Keep it
    /// unchanged and URL-encode it.
    pub item_id: String,
}

/// One memory a fleet holds.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Memory {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// Fleet identifier (version 7 universally unique identifier, or UUID).
    pub fleet_id: String,
    /// Memory entry key.
    pub key: String,
}

/// One access restriction on a fleet.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct AccessRestriction {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// Fleet identifier (version 7 universally unique identifier, or UUID).
    pub fleet_id: String,
    /// Access restriction identifier (version 7 universally unique identifier, or UUID).
    pub access_restriction_id: String,
}

/// One configured checkout repository on a fleet.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct FleetRepository {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// Fleet identifier (version 7 universally unique identifier, or UUID).
    pub fleet_id: String,
    /// Configured repository row identifier (version 7 universally unique identifier, or UUID).
    pub repository_id: String,
}

/// One secret in a workspace, addressed by the name it was stored under.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Secret {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// The name the secret is stored under.
    pub name: String,
}

/// One approval gate.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct Gate {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// Approval gate identifier (version 7 universally unique identifier, or UUID).
    pub gate_id: String,
}

/// Deciding one approval gate.
///
/// The decision is a path segment rather than a custom verb because `matchit`
/// refuses a literal after a parameter inside one segment.
#[derive(Debug, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct GateDecision {
    /// Workspace identifier (version 7 universally unique identifier, or UUID).
    pub workspace_id: String,
    /// Approval gate identifier (version 7 universally unique identifier, or UUID).
    pub gate_id: String,
    /// What to do with the gate: `approve` or `deny`.
    pub decision: String,
}
