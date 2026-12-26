//! `route_meta` is total, and the table it replaced is gone.
//!
//! Totality itself is rustc's job: `Route::meta` is an exhaustive match at two
//! levels, so a new family or a new route inside one fails the build until
//! every fact about it is chosen. There is no test that can prove that, and a
//! test that tried would be asserting the compiler works.
//!
//! What these prove is what the compiler cannot: that the roster a walk sees
//! is the whole enum rather than whatever somebody remembered to add to `ALL`,
//! and that the facts in the table are internally coherent — a template that
//! is really a template, a stream that is really long-lived, a scope ladder
//! that never asks for MORE on a read than on the write beside it.
//! The last of those is the one worth having. A table that answered with an
//! `else` arm would need a runtime walk over hand-maintained name lists to
//! catch a missed route; the whole point of keeping every fact in one
//! `RouteMeta` is that no list survives to drift.
//!
//! The scope ladder — each method's rung, in order — is `route_meta_scopes.rs`,
//! and template/load-shed/ownership policy checks are `route_meta_policy.rs`.
#![cfg(feature = "test-util")]

use std::collections::HashSet;

use afd_http::route::{
    AdminRoute, AppRoute, AuthRoute, FleetRoute, McpRoute, OpsRoute, Route, RunnerOpsRoute,
    RunnerRoute, TenantRoute, WebhookRoute, WorkspaceRoute,
};

/// The route count the surface is pinned to. Stated as a number so the surface
/// cannot quietly shed part of itself: a family that lost a route would
/// otherwise pass every other test here.
const PINNED_ROUTE_COUNT: usize = 76;

/// Routes the pinned count includes that this daemon deliberately does not table.
///
/// One. `/v1/fleets/streams`, dropped on purpose — see
/// `afd_http::route::runner_ops` for the reasoning. Counted rather than
/// subtracted inline so the divergence has to be justified to change: another
/// route going missing still fails this test, which is the whole reason the
/// count is pinned.
const DECLARED_DIVERGENCES: usize = 1;

/// Verbs the pinned count holds as one member that this union spells apart.
///
/// One: the runner record's retirement. `DELETE /v1/admin/runners/{id}` is
/// counted with the runner patch in the pinned count, and here it is
/// `RunnerOpsRoute::Delete` with its own meta.
const VERB_SPLITS: usize = 1;

/// Routes this daemon serves beyond the pinned count.
///
/// Seventeen: `GET /v1/users/me`, plus the eight team-account routes: an account's invites, one
/// invite, sending its email again, its members, one member, the invites
/// waiting for the caller, accepting one, and a workspace's member names —
/// plus the two tool-call record routes: the runner's post of each call in
/// full, and the read of one call — plus the two shared-memory routes: the
/// runner's recall past its window, and a fleet's memory-access grants — plus
/// the four run routes a running fleet manages its own schedules and speaks
/// to its thread through: the schedules, one schedule, one schedule's runs, and
/// the messages.
///
/// A term of its own rather than a larger [`PINNED_ROUTE_COUNT`]: an addition
/// hidden inside the pin would make the next one indistinguishable from a
/// dropped route.
const POST_PORT_ADDITIONS: usize = 17;

/// Routes that set up a fleet in chat added, counted apart for the reason
/// [`POST_PORT_ADDITIONS`] is.
///
/// Fourteen: a creator's drafts, one draft, its messages and its
/// setup-progress stream, and the models a draft may run on; the
/// workspace's Plugin entries it owns, one entry, an entry's revisions and one
/// pinned revision; applying a reviewed improvement to a fleet; and the four
/// runner routes a setup run works through: its activity, its model
/// calls, its renewal and its report.
const CHAT_SETUP_ADDITIONS: usize = 14;

/// Settled period reports, read from the daily usage rollup, and the removed
/// per-activity charges route, kept so it answers `410 Gone`.
const BILLING_REPORT_ADDITIONS: usize = 2;

/// The creator-private editor read joins the current fleet with bounded history.
const SETUP_CONTEXT_ADDITIONS: usize = 1;

/// The first-trigger Svix URL was replaced by the existing per-source route.
const RETIRED_WEBHOOK_ROUTES: usize = 1;

/// Current-work collection/detail, run-scoped decision reservation/receipt, and run task control.
const DURABLE_TASK_ADDITIONS: usize = 17;

/// The run route a running fleet is assigned the messages it receives through.
const FOLD_ADDITIONS: usize = 1;
/// Native runner sessions replace the polling routes as the runtime wiring completes.
const RUNNER_STREAM_ADDITIONS: usize = 1;
/// Six polling and run-update routes plus four setup-run routes now use native frames.
const RETIRED_RUNNER_HTTP_ROUTES: usize = 10;

/// The two platform catalogue routes and the redundant owned collection were retired.
const RETIRED_CATALOGUE_ROUTES: usize = 3;

/// A tenant's own runners: register, list, read, manage and delete (M246).
const TENANT_RUNNER_ADDITIONS: usize = 5;

/// A fleet steering another fleet, and reading the workspace's fleets and one
/// fleet's events, through the run it runs.
const FLEET_TO_FLEET_ADDITIONS: usize = 3;

/// Stop on a draft's turn. A fleet turn's Stop is a `PATCH` on the
/// turn route it already reads, so it adds a verb and no route.
const STOP_ADDITIONS: usize = 1;

/// The workspace's four Plugin routes — its entries, one entry, an entry's
/// revisions and one revision — went with Plugins.
const RETIRED_PLUGIN_ROUTES: usize = 4;

/// The dashboard preference write went with `identity.user_preferences`.
const RETIRED_PREFERENCE_ROUTES: usize = 1;

/// A fleet is a chat from its first message, so what set one up went: a
/// creator's drafts, one draft, its messages, its setup-progress stream and
/// its turn's Stop, applying a reviewed revision to a fleet, and the
/// setup-context read. The workspace's model choices stay.
const RETIRED_SETUP_ROUTES: usize = 7;

/// What may wake a fleet and what it asks to hold, which the fleet now adds
/// itself: a fleet's triggers and one trigger, read and removed by a person;
/// the run's triggers and one trigger, which the fleet adds, reads and
/// removes; and the run's request for a secret or an integration.
const FLEET_SELF_SERVICE_ADDITIONS: usize = 5;

/// A platform operator's rotation of one workspace's checkpoint key.
const CHECKPOINT_KEY_ADDITIONS: usize = 1;

/// Fenced searches and page extracts through platform web vendors.
const RUN_WEB_ADDITIONS: usize = 2;

/// Fenced push notifications through the connected notification vendor.
const RUN_NOTIFY_ADDITIONS: usize = 1;

/// Fenced runner PostgreSQL timers: list/create collection and cancel member.
const RUN_TIMER_ADDITIONS: usize = 2;

/// Cross-turn asynchronous subagent routes: runner role define, `invoke/list/kill_all`,
/// single kill, cross-lane message, and tenant fleet subagent listing.
const SUBAGENT_ADDITIONS: usize = 5;

/// Native PostgreSQL scheduling retired the external scheduler callback ingress
/// route and `POST .../schedules/{id}/sync`.
const RETIRED_EXTERNAL_SCHEDULER_ROUTES: usize = 2;

/// Workspace remote HTTP MCP servers: collection, item, and live probe (`M268_002`).
const MCP_SERVER_ADDITIONS: usize = 3;

/// Retired 5 custom `/v1/auth/sessions*` routes and added 1 `/v1/auth/cli-config`.
const RETIRED_AUTH_SESSION_ROUTES: usize = 4;

/// Retired `/v1/cli-credentials` and `/v1/cli-credentials/{id}` — CLI uses pure OIDC tokens.
const RETIRED_CLI_CREDENTIAL_ROUTES: usize = 2;

/// Retired `/integration-grants` and `/integration-grants/{grant_id}` (2 routes)
/// and added `/access`, `/access-restrictions`, `/access-restrictions/{access_restriction_id}`,
/// `/repositories`, and `/repositories/{repository_id}` (5 routes, net +3).
const ACCESS_AND_REPOSITORY_ADDITIONS: usize = 3;

/// Save a committed file from a turn.
const TURN_UPLOAD_DOWNLOAD_ADDITIONS: usize = 1;
/// Fenced runner publication and authorized turn download.
const ARTIFACT_ADDITIONS: usize = 2;
/// The MCP server AI apps connect to, and its two discovery addresses.
const MCP_ENDPOINT_ADDITIONS: usize = 3;
/// Organization-scoped GitHub App repository and branch discovery routes.
const GITHUB_DISCOVERY_ADDITIONS: usize = 2;
/// Retired `/v1/ingress/{provider}` after unifying GitHub App webhooks onto
/// `/v1/apps/{provider}/events`.
const RETIRED_APP_INGRESS_ROUTES: usize = 1;

/// What this daemon's union must carry.
const RUST_ROUTE_COUNT: usize = PINNED_ROUTE_COUNT - DECLARED_DIVERGENCES
    + VERB_SPLITS
    + POST_PORT_ADDITIONS
    + CHAT_SETUP_ADDITIONS
    + BILLING_REPORT_ADDITIONS
    + SETUP_CONTEXT_ADDITIONS
    + DURABLE_TASK_ADDITIONS
    + FOLD_ADDITIONS
    + RUNNER_STREAM_ADDITIONS
    + TENANT_RUNNER_ADDITIONS
    + FLEET_TO_FLEET_ADDITIONS
    + STOP_ADDITIONS
    + FLEET_SELF_SERVICE_ADDITIONS
    + CHECKPOINT_KEY_ADDITIONS
    + RUN_WEB_ADDITIONS
    + RUN_NOTIFY_ADDITIONS
    + RUN_TIMER_ADDITIONS
    + SUBAGENT_ADDITIONS
    + MCP_SERVER_ADDITIONS
    + ACCESS_AND_REPOSITORY_ADDITIONS
    - RETIRED_WEBHOOK_ROUTES
    - RETIRED_RUNNER_HTTP_ROUTES
    - RETIRED_CATALOGUE_ROUTES
    - RETIRED_PLUGIN_ROUTES
    - RETIRED_PREFERENCE_ROUTES
    - RETIRED_SETUP_ROUTES
    - RETIRED_EXTERNAL_SCHEDULER_ROUTES
    - RETIRED_AUTH_SESSION_ROUTES
    - RETIRED_CLI_CREDENTIAL_ROUTES
    + TURN_UPLOAD_DOWNLOAD_ADDITIONS
    + ARTIFACT_ADDITIONS
    + MCP_ENDPOINT_ADDITIONS
    + GITHUB_DISCOVERY_ADDITIONS
    - RETIRED_APP_INGRESS_ROUTES;

/// Every family's roster is reachable from `Route::all`, and nothing is
/// counted twice.
///
/// `ALL` is hand-written per family, which is exactly the kind of list that
/// drifts — so this pins the total and the uniqueness rather than trusting it.
#[test]
fn test_every_route_is_walked_exactly_once() {
    let walked: Vec<Route> = Route::all().collect();
    let unique: HashSet<Route> = walked.iter().copied().collect();

    assert_eq!(
        walked.len(),
        unique.len(),
        "a route appears twice in the walk: some family's ALL repeats one"
    );
    assert_eq!(
        walked.len(),
        RUST_ROUTE_COUNT,
        "the walk covers {} routes; the pinned count is {PINNED_ROUTE_COUNT} and \
         this daemon declares {DECLARED_DIVERGENCES} of them untabled — a route \
         was dropped or added without the count moving with it",
        walked.len()
    );

    let family_totals = OpsRoute::ALL.len()
        + AuthRoute::ALL.len()
        + TenantRoute::ALL.len()
        + AdminRoute::ALL.len()
        + WebhookRoute::ALL.len()
        + WorkspaceRoute::ALL.len()
        + FleetRoute::ALL.len()
        + AppRoute::ALL.len()
        + RunnerRoute::ALL.len()
        + RunnerOpsRoute::ALL.len()
        + McpRoute::ALL.len();
    assert_eq!(
        walked.len(),
        family_totals,
        "Route::all skips a family — it chains them by hand, so a new family \
         compiles without being walked"
    );
}
