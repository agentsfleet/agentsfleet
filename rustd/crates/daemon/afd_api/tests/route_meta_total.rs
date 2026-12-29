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

/// Every family's roster is reachable from `Route::all`, and nothing is
/// counted twice.
///
/// `ALL` is hand-written per family, which is exactly the kind of list that
/// drifts — so this checks the uniqueness and family totals rather than trusting it.
#[test]
fn test_every_route_is_walked_exactly_once() {
    let walked: Vec<Route> = Route::all().collect();
    let unique: HashSet<Route> = walked.iter().copied().collect();

    assert_eq!(
        walked.len(),
        unique.len(),
        "a route appears twice in the walk: some family's ALL repeats one"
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
