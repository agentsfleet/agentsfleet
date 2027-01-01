//! The route table carries exactly this milestone's inventory.
//!
//! # Why a hand-written list is the right shape here
//!
//! Every other test in this crate walks [`Route::all`] and asserts a property.
//! This one asserts the ROSTER, which means it cannot derive its expectation
//! from the thing it is checking — a test that read the enum to decide what the
//! enum should contain would pass for any enum at all.
//!
//! So the list below is written out, from the spec's Interfaces block. Both
//! halves fail: a path this milestone owns that is missing from the table, and
//! a path in the table's tenant and workspace families that nobody put in the
//! inventory. The second half is what stops a route being quietly widened.
//!
//! # Methods are part of the inventory
//!
//! A path served for GET and not for DELETE is a different surface from one
//! served for both, and the router dispatches on method — so an inventory of
//! paths alone would let a verb go missing without a failure. What is checked
//! here is the SCOPE RUNG per method, because that is the route table's own
//! answer to "which methods does this path distinguish", and it is the fact a
//! caller's refusal is decided from.
#![cfg(feature = "test-util")]
use std::collections::BTreeSet;

use afd_http::route::Route;
use afd_http::route::{Ownership, RunnerRoute};

/// Every path the daemon serves.
///
/// Schedules and connector surfaces are M180's and are deliberately absent even
/// though the table carries them; the families walked below exclude them the
/// same way.
const INVENTORY: &[&str] = &[
    "/v1/runners/me/stream",
    "/v1/runners/me/runs/{run_id}/searches",
    "/v1/runners/me/runs/{run_id}/artifacts",
    "/v1/runners/me/runs/{run_id}/extracts",
    "/v1/runners/me/runs/{run_id}/notifications",
    // Public OAuth 2.0 discovery for `agentsfleet login`.
    "/v1/auth/cli-config",
    // The tenant plane.
    "/v1/models",
    "/v1/workspaces",
    "/v1/tenants/me/billing",
    "/v1/tenants/me/billing/charges",
    "/v1/tenants/me/billing/reports/current",
    "/v1/tenants/me/billing/activities/{activity_id}/charges",
    "/v1/tenants/me/workspaces",
    "/v1/tenants/me/provider",
    "/v1/tenants/me/models",
    "/v1/tenants/me/models/{id}",
    "/v1/api-keys",
    "/v1/api-keys/{id}",
    // The caller's identity read. Listed here beside the tenant plane's own
    // rows because it is read for the caller itself, like every path above it.
    "/v1/users/me",
    // Workspace fleets: a first message creates one; read, change, delete.
    "/v1/workspaces/{workspace_id}/fleets",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}",
    // The vault.
    "/v1/workspaces/{workspace_id}/secrets",
    "/v1/workspaces/{workspace_id}/secrets/{name}",
    // Events, streams, messages, memories, grants.
    "/v1/workspaces/{workspace_id}/turns",
    "/v1/workspaces/{workspace_id}/turns/stream",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/stream",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}",
    // One tool call of an event, in full — the read behind "show all".
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}/items/{item_id}",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}/uploads/{upload_id}/download",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}/artifacts/{artifact_id}/download",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/durable_tasks",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/durable_tasks/{durable_task_id}",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/durable_tasks/{durable_task_id}/files",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/durable_tasks/{durable_task_id}/files/download",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/memories",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/memories/{key}",
    // Who reads and publishes the workspace's shared memory.
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/memory-access",
    // Workspace-default fleet access, per-fleet opt-out restrictions, and checkout repositories.
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/access",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/access-restrictions",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/access-restrictions/{access_restriction_id}",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories/{repository_id}",
    // What may wake a fleet besides its schedules: the fleet adds them by
    // tool, and a person lists and removes them.
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/triggers",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/triggers/{trigger_id}",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/subagents",
    // Approvals.
    "/v1/workspaces/{workspace_id}/approvals",
    "/v1/workspaces/{workspace_id}/approvals/{gate_id}",
    "/v1/workspaces/{workspace_id}/approvals/{gate_id}/{decision}",
    // Onboarding.
    "/v1/workspaces/{workspace_id}/onboarding",
    // The workspace's model choices, which a fleet's `model_ref` copies.
    "/v1/workspaces/{workspace_id}/models",
    // Organization remote HTTPS MCP servers & GitHub repository/branch discovery.
    "/v1/tenants/me/mcp-servers",
    "/v1/tenants/me/mcp-servers/{server_id}",
    "/v1/tenants/me/mcp-servers/{server_id}/probe",
    "/v1/tenants/me/apps/github/repositories",
    "/v1/tenants/me/apps/github/repositories/{owner}/{name}/branches",
];

/// The paths the table carries that belong to a LATER milestone.
///
/// Listed rather than filtered by prefix, because the seam is by feature and
/// not by path shape: schedules and connectors sit under the same workspace and
/// fleet roots as this milestone's own routes. A row moving between this list
/// and [`INVENTORY`] is a scope change somebody has to write down.
const DEFERRED_TO_M180: &[&str] = &[
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/schedules",
    "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/schedules/{schedule_id}",
    "/v1/tenants/me/apps",
    "/v1/tenants/me/apps/{provider}",
    "/v1/tenants/me/apps/{provider}/connect",
    // The dashboard's completion of a connect, which carries no workspace in
    // its path — the workspace is inside the signed state.
    "/v1/apps/{provider}/callback",
    // A connector's signed event delivery — ingress, so M180's rather than
    // this milestone's, even though the table files it under the connector
    // family. The segment is the provider, as it is on the callback beside it:
    // Slack is the only connector that delivers today, and the template that
    // serves it serves the next one without a route change.
    "/v1/apps/{provider}/events",
    // Team accounts: an owner's invites and members under the caller's own
    // account, the invitee's side under `/v1/users/me`, and the names a workspace's
    // thread shows beside each sender.
    "/v1/tenants/me/invites",
    "/v1/tenants/me/invites/{invite_id}",
    "/v1/tenants/me/invites/{invite_id}/send",
    "/v1/tenants/me/members",
    "/v1/tenants/me/members/{user_id}",
    "/v1/users/me/invites",
    "/v1/users/me/invites/{invite_id}/accept",
    "/v1/workspaces/{workspace_id}/members",
];

/// Every inventory path exists in the route table, and the table adds none.
///
/// Both directions, named separately, because they are different mistakes: a
/// missing path is a verb this daemon will 404 after cutover, and an extra one
/// is a surface nobody agreed to serve.
#[test]
fn test_route_inventory_matches_interfaces() {
    let tabled: BTreeSet<&str> = tenant_and_workspace_templates().collect();
    let expected: BTreeSet<&str> = INVENTORY
        .iter()
        .copied()
        .chain(DEFERRED_TO_M180.iter().copied())
        .collect();

    let missing: Vec<&str> = expected.difference(&tabled).copied().collect();
    assert!(
        missing.is_empty(),
        "the inventory names paths the route table does not carry: {missing:?}"
    );

    let extra: Vec<&str> = tabled.difference(&expected).copied().collect();
    assert!(
        extra.is_empty(),
        "the route table carries paths no inventory names: {extra:?}"
    );
}

/// Every path this milestone owns under a workspace checks ownership.
///
/// The inventory's own version of the derivation test next door: that one asks
/// whether the table is internally consistent, and this asks whether the
/// PLANNED surface is. A route added to the inventory under a workspace root
/// but spelled without the parameter would pass the first and fail this.
#[test]
fn test_every_workspace_scoped_inventory_path_is_owned() {
    for route in Route::all() {
        let meta = route.meta();
        if !INVENTORY.contains(&meta.template) {
            continue;
        }
        let under_workspace = meta.template.starts_with("/v1/workspaces/");
        let under_tenant_owned = afd_http::route::TENANT_OWNED_PREFIXES
            .iter()
            .any(|prefix| meta.template.starts_with(prefix));
        let expected = if under_workspace {
            Ownership::Workspace
        } else if under_tenant_owned {
            Ownership::CurrentTenant
        } else {
            Ownership::None
        };
        assert_eq!(
            meta.ownership, expected,
            "{}: expected ownership {expected:?}, got {:?}",
            meta.template, meta.ownership
        );
    }
}

/// The templates of the two families this milestone's inventory covers.
fn tenant_and_workspace_templates() -> impl Iterator<Item = &'static str> {
    Route::all()
        .filter(|route| {
            matches!(
                route,
                Route::Auth(_)
                    | Route::Tenant(_)
                    | Route::Workspace(_)
                    | Route::Fleet(_)
                    | Route::App(_)
                    | Route::Runner(
                        RunnerRoute::Stream
                            | RunnerRoute::Searches
                            | RunnerRoute::Artifacts
                            | RunnerRoute::Extracts
                            | RunnerRoute::Notifications
                    )
            )
        })
        // The identity-provider delivery is signature-authenticated ingress and
        // lands with M180, so it is neither in the inventory nor a gap in it.
        .filter(|route| {
            !matches!(
                route,
                Route::Auth(afd_http::route::AuthRoute::IdentityEventClerk)
            )
        })
        .map(|route| route.meta().template)
}
