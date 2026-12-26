//! Route table policy invariants split out of `route_meta_total.rs`.
//!
//! Covers template cardinality, load-shedding exemptions, and the ownership
//! versus guard invariant across every route in [`Route::all`].
#![cfg(feature = "test-util")]

use afd_http::route::{
    FleetRoute, Guard, OpsRoute, Route, RouteClass, RunnerRoute, WorkspaceRoute,
};

/// Every route names a template, and a template is a template.
///
/// The `http.route` attribute has to be low-cardinality or it is worse than
/// nothing: a concrete path carries workspace, fleet and secret identifiers,
/// which would put tenant identity into span attributes AND give the tracing
/// backend one route value per request. A literal that still contains a real
/// identifier is the way that goes wrong quietly.
#[test]
fn test_every_template_is_a_low_cardinality_literal() {
    for route in Route::all() {
        let template = route.meta().template;
        assert!(
            template.starts_with('/'),
            "{route:?} has a template that is not a path: {template:?}"
        );
        assert!(
            !template.ends_with('/'),
            "{route:?} has a trailing slash, which makes two spellings of one route: {template:?}"
        );
        assert_eq!(
            template.matches('{').count(),
            template.matches('}').count(),
            "{route:?} has an unbalanced parameter brace: {template:?}"
        );
    }
}

/// The two event tails and the native runner stream share the separate stream
/// limit, and only the two probes are exempt from shedding.
///
/// Every route states its class, so the default is not a fallthrough and no
/// hand-maintained name list is needed. What is left to prove is the POLICY:
/// that the exemptions are the ones we meant, and that nothing quietly joined
/// them.
#[test]
fn test_only_probes_and_streams_escape_the_request_ceiling() {
    let ops: Vec<Route> = Route::all()
        .filter(|route| route.meta().class == RouteClass::Ops)
        .collect();
    let streams: Vec<Route> = Route::all()
        .filter(|route| route.meta().class == RouteClass::Stream)
        .collect();

    assert_eq!(
        ops,
        vec![Route::Ops(OpsRoute::Healthz), Route::Ops(OpsRoute::Readyz)],
        "a route became un-sheddable. Never shedding is a promise about an \
         instance under load, and it belongs to probes only."
    );
    assert_eq!(
        streams,
        vec![
            Route::Workspace(WorkspaceRoute::TurnsStream),
            Route::Fleet(FleetRoute::TurnsStream),
            Route::Runner(RunnerRoute::Stream),
        ],
        "a route joined the stream class. That moves it off the request \
         ceiling and onto the stream limit, which is a capacity decision."
    );
}

/// Every workspace-addressed route carries the ownership check, and no other does.
///
/// The one property that, if it broke, would break silently and in exactly the
/// wrong direction: a route deriving `Ownership::None` by accident serves one
/// tenant's rows to another with nothing failing. That cross-workspace read is
/// why the derived answer is checked against the template here rather than
/// trusted.
///
/// The check is deliberately written the OTHER way round from the derivation:
/// this asks `str::contains` at runtime, where `Ownership::of` walks bytes in a
/// `const fn`. Two implementations of one predicate that must agree is the
/// point — a bug in the `const` scanner shows up here rather than in production.
#[test]
fn test_ownership_is_checked_exactly_where_the_path_names_a_workspace() {
    for route in Route::all() {
        let meta = route.meta();
        let expected = if meta.template.contains(afd_http::route::WORKSPACE_PARAMETER) {
            afd_http::route::Ownership::Workspace
        } else if afd_http::route::TENANT_OWNED_PREFIXES
            .iter()
            .any(|prefix| meta.template.starts_with(prefix))
        {
            afd_http::route::Ownership::CurrentTenant
        } else {
            afd_http::route::Ownership::None
        };
        assert_eq!(
            meta.ownership, expected,
            "{}: expected ownership {expected:?}, got {:?}",
            meta.template, meta.ownership
        );
    }
}

/// A route that checks ownership is a route that proved a credential first.
///
/// Ownership asks whose an object is, which is a question about an identity —
/// so a route asking it with no bearer to identify would be asking about
/// nobody. The layer would then refuse every request, which is safe and useless;
/// this fails the build instead, at the table, where the mistake is.
#[test]
fn test_every_owned_route_is_also_guarded() {
    for route in Route::all() {
        let meta = route.meta();
        if meta.ownership.is_checked() {
            assert_eq!(
                meta.guard,
                Guard::Bearer,
                "{} checks ownership, so it must prove a tenant credential",
                meta.template
            );
        }
    }
}
