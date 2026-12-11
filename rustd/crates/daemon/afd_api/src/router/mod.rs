//! The router, built from the route table rather than beside it.
//!
//! # What is mounted, and what is only tabled
//!
//! [`Route`] carries every endpoint identity this product has; this binary
//! serves a subset of them.
//! The gap is deliberate and it is STATED: [`handler_for`] is a total match
//! over every family AND every route within a family, so an endpoint whose
//! handler has not been ported yet says so in an arm rather than by being
//! absent from a list. When a verb lands, its arm changes and the mounting loop
//! needs no edit.
//!
//! An unmounted route answers 404, which is the truth — this binary does not
//! serve it. A 501 would claim the endpoint exists here and is merely
//! unfinished, and a caller cannot act on that distinction anyway.
//!
//! # Three facts, three layers, decided once per route
//!
//! A route's middleware chain is a constant in the table, so it is read once,
//! while the router is BUILT, rather than re-decided on every request: a route
//! that is not metered has no in-flight layer in its stack to consult, and a
//! route with no guard has no authenticator in its stack to reach. The request
//! path costs what the route actually needs and not one branch more.
//!
//! The order is load-bearing. The in-flight ceiling is outermost: a shed has to stay
//! cheaper than the work it refuses, and proving a credential means a datastore
//! round trip. Authentication and the capability
//! gate come next, so a handler never runs for a caller who should not reach
//! it. Ownership is innermost, because it is the only one of the three that
//! runs a statement — a caller who is over the ceiling or short a capability is
//! refused before this daemon reaches Postgres on their behalf.
//!
//! Nothing is left for a handler to remember. An ownership check called by hand
//! at the top of every workspace handler would make a handler that forgets it
//! a cross-tenant read with nothing failing. Here it is mounted from the
//! route's own template (`Ownership::of`), so forgetting is not a thing a
//! handler can do.
//!
//! # HEAD
//!
//! Refused for the whole daemon, in one place. agentsfleetd serves no HEAD:
//! every route names its methods, and none names HEAD. axum would answer it
//! anyway — `method_routing.rs` tries the `head` route and then FALLS THROUGH
//! to `get`, so every `get()` handler answers HEAD unless something stops it.
//!
//! Stopping it per route would mean remembering `.head(refuse)` once for every
//! route. It is one fact about the daemon, so it is one layer.

mod mount;
pub(crate) mod probes;
mod trace;

use std::num::NonZeroUsize;
use std::sync::Arc;

use axum::Router;
use axum::error_handling::HandleErrorLayer;
use axum::extract::DefaultBodyLimit;
use axum::extract::Request;
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::MethodRouter;
use http::{Method, StatusCode, Uri};
use tower::limit::GlobalConcurrencyLimitLayer;
use tower::load_shed::LoadShedLayer;
use tower::util::MapRequestLayer;
use tower::{BoxError, ServiceBuilder};
use tower_http::request_id::{PropagateRequestIdLayer, SetRequestIdLayer};

use crate::auth::{Gate, Owner, own, plane_of, prove};
use crate::in_flight::shed;
use crate::route::RouteClass;
use crate::route::{Route, RouteMeta};
use afd_api_ingress::services::IngressPlane;
use afd_api_operator::OperatorPlane;
use afd_api_runner::services::RunnerPlane;
use afd_api_tenant::services::TenantPlane;

pub use self::probes::{Dependencies, ReadyInputs, ready_decision};
pub use self::trace::record as trace_requests;

/// Everything one mounted route is served through, as a single bound.
///
/// A trait alias in the only spelling Rust has for one: an empty trait with
/// the readiness probe and every plane as supertraits, and a blanket
/// implementation so nothing has to name it. It exists because the set appears
/// on the router and on every mounting helper, and five bounds written at each
/// is that many places for them to fall out of step.
///
/// Deliberately NOT called `Plane`. `afd_auth::Plane` is the credential plane —
/// tenant or runner — and these files import both; one name for two ideas is
/// how a reader ends up believing the router is parameterised by which
/// credential it accepts.
pub trait Serving: Dependencies + TenantPlane + RunnerPlane + OperatorPlane + IngressPlane {}

impl<D> Serving for D where
    D: Dependencies + TenantPlane + RunnerPlane + OperatorPlane + IngressPlane
{
}

/// The router this daemon serves.
///
/// Walks [`Route::all`] rather than listing paths, so the templates a request
/// is matched against are the same strings the span attributes and the scope
/// table are written from. A path cannot be mounted here under a spelling the
/// table does not know, and it cannot be mounted under a guard its own row does
/// not declare.
///
/// Every route but the runner's reads a body of at most `max_request_body`
/// bytes (`[server] max_request_body_mib`), unless its own mount names the
/// larger limit its text or frame ceiling derives.
pub fn build<D: Serving>(
    dependencies: Arc<D>,
    max_in_flight: NonZeroUsize,
    max_request_body: usize,
) -> Router {
    let (mut api, mut open) = (Router::new(), Router::new());
    let (mounted, merged) = mounted_routes(&dependencies, max_request_body);
    for ((class, template), handler) in merged {
        if class == RouteClass::Api {
            api = api.route(template, handler);
        } else {
            open = open.route(template, handler);
        }
    }
    let router = open.merge(limited(api, max_in_flight));
    let tabled = Route::all().count();
    tracing::info!(mounted, tabled, event = "router_built", "router built");
    router
        .route_layer(from_fn(refuse_head))
        .route_layer(from_fn(trace::record))
        .route_layer(from_fn_with_state(
            Arc::clone(&dependencies),
            crate::telemetry::record::<D>,
        ))
        .with_state(dependencies)
        // Every request, matched or not: an `x-request-id` minted here, made
        // the id every refusal under it carries, and echoed on the response.
        // Outermost last.
        .layer(from_fn(afd_http::request_id::scope))
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(afd_http::request_id::Mint))
        // In front of the stamp: a caller's id is never accepted, so the stamp
        // always mints ours.
        .layer(MapRequestLayer::new(afd_http::request_id::drop_incoming))
}

/// One mounted template and the method router that serves it.
///
/// Named because the pair travels together out of [`mounted_routes`] and back
/// into the merge loop; the tuple spelled inline reads as noise at both ends.
type MountedRoute<D> = ((RouteClass, &'static str), MethodRouter<Arc<D>>);

fn mounted_routes<D: Serving>(
    dependencies: &Arc<D>,
    max_request_body: usize,
) -> (usize, Vec<MountedRoute<D>>) {
    let mut mounted = 0usize;
    let mut merged = Vec::with_capacity(Route::all().count());
    for route in Route::all() {
        let Some(handler) = mount::handler_for::<D>(route) else {
            continue;
        };
        // Outside the mount's own limit, so a route that names a larger one
        // keeps it. The runner's routes are bounded by its frame instead.
        let handler = if matches!(route, Route::Runner(_)) {
            handler
        } else {
            handler.layer(DefaultBodyLimit::max(max_request_body))
        };
        // Hoisted for the same reason every other call-bearing log field
        // in this crate is: the `log` bridge duplicates the expression and
        // llvm-cov scores the dead copy.
        let meta = route.meta();
        let template = meta.template;
        let class = meta.class;
        tracing::debug!(template, ?class, event = "route_mounted", "route mounted");
        let handler = layered(handler, route, meta, dependencies);
        // Counts route identities, not unique paths. Two identities sharing one
        // template remain two separately tabled pieces of the surface.
        mounted += 1;
        match merged
            .iter_mut()
            .find(|(known, _)| *known == (class, template))
        {
            // The handler already carries only its own route's layers. Merging
            // preserves those per-method services without making an open GET
            // and a bearer DELETE share an authenticator.
            Some((_, existing)) => {
                // `MethodRouter::merge` consumes both sides and a `&mut` cannot
                // be moved out of, so something has to stand in its place for
                // the instant between the take and the put back. An EMPTY
                // router rather than one wrapping a stub handler: the stub's
                // body was unreachable by construction, which is a body no test
                // can ever execute and no reader can ever check.
                let combined = std::mem::replace(existing, MethodRouter::new());
                *existing = combined.merge(handler);
            }
            None => merged.push(((class, template), handler)),
        }
    }
    (mounted, merged)
}

/// The mount for `route` with none of its layers, or `None` if it is unserved.
///
/// Exposed to bind [`crate::route::Route::verbs`] — a DECLARATION — to what is
/// actually mounted, which nothing in the type system does: a `MethodRouter` is
/// opaque once built, so the methods a handler was mounted under cannot be read
/// back out of it. A suite discovers them by probing instead.
///
/// It has to be the UN-layered router, and that is a measurement rather than a
/// preference. [`MethodRouter::layer`] wraps the 405 fallback as well as the
/// handlers, so on a guarded route an unserved method meets the authenticator
/// before it reaches that fallback and is refused 401 — which is
/// indistinguishable from a served method to a probe. Against the built router
/// every `Guard::Bearer` template reports all five verbs.
#[cfg(feature = "test-util")]
#[must_use]
pub fn unlayered_mount<D: Serving>(route: Route) -> Option<MethodRouter<Arc<D>>> {
    mount::handler_for::<D>(route)
}

/// Wraps `handler` in exactly the layers its route's row calls for.
///
/// Outermost last, which is how `tower` composes. A route that is not guarded
/// comes back untouched.
fn layered<D: Serving>(
    handler: MethodRouter<Arc<D>>,
    route: Route,
    meta: RouteMeta,
    dependencies: &Arc<D>,
) -> MethodRouter<Arc<D>> {
    // Innermost, so it runs LAST of the three and closest to the handler. That
    // ordering is the whole cost argument: ownership is the only one of the
    // three that reaches a datastore, and a caller who is over the ceiling or
    // short a capability must be refused before this daemon runs a statement
    // for them.
    let owned = if meta.ownership.is_checked() {
        let owner = Owner::new(Arc::clone(dependencies), meta);
        handler.layer(from_fn_with_state(owner, own::<D>))
    } else {
        handler
    };
    authenticate_route(owned, route, meta, dependencies)
}

/// `router`'s routes counted against one in-flight ceiling of `limit`.
///
/// Mounted once over the API route group, outside each route's own
/// authentication, so a shed costs no datastore round trip: tower's
/// concurrency limit, shedding rather than queueing, with the overload
/// answered as [`shed`]. Probe and stream routes are never inside it.
pub fn limited<S>(router: Router<S>, limit: NonZeroUsize) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    router.route_layer(
        ServiceBuilder::new()
            .layer(HandleErrorLayer::new(
                move |uri: Uri, _overloaded: BoxError| std::future::ready(shed(limit, &uri)),
            ))
            .layer(LoadShedLayer::new())
            .layer(GlobalConcurrencyLimitLayer::new(limit.get())),
    )
}

/// Choose authentication once from the route's declared guard and traffic class.
fn authenticate_route<D: Serving>(
    handler: MethodRouter<Arc<D>>,
    route: Route,
    meta: RouteMeta,
    dependencies: &Arc<D>,
) -> MethodRouter<Arc<D>> {
    use afd_api_tenant::CliCredentialMintAuthentication;
    use afd_http::auth::{BearerAuthentication, RunnerStreamAuthentication};
    if matches!(
        route,
        Route::Tenant(crate::route::TenantRoute::CliCredentials)
    ) {
        let authentication = CliCredentialMintAuthentication::new(Arc::clone(dependencies));
        return handler.layer(from_fn_with_state(
            Gate::new(authentication, meta),
            prove::<CliCredentialMintAuthentication<D>>,
        ));
    }
    match (meta.guard, meta.class, plane_of(meta.guard)) {
        (crate::route::Guard::RunnerBearer, RouteClass::Stream, _) => {
            let authentication = RunnerStreamAuthentication::new(Arc::clone(dependencies));
            handler.layer(from_fn_with_state(
                Gate::new(authentication, meta),
                prove::<RunnerStreamAuthentication<D>>,
            ))
        }
        (_, _, Some(plane)) => {
            let authentication = BearerAuthentication::new(Arc::clone(dependencies), plane);
            handler.layer(from_fn_with_state(
                Gate::new(authentication, meta),
                prove::<BearerAuthentication<D>>,
            ))
        }
        _ => handler,
    }
}

/// Refuses HEAD before it can be answered by a GET handler.
///
/// 405 with an empty body, matching `common.respondMethodNotAllowed`. No
/// `Allow` header, and that is a known gap rather than an oversight: RFC 9110
/// asks a 405 to name the methods that WOULD work, and this layer sits in
/// front of the router precisely so it does not need to know which route it is
/// refusing for. Naming a partial set would be worse than naming none.
async fn refuse_head(request: Request, next: Next) -> Response {
    if request.method() == Method::HEAD {
        // `debug`, not `warn`: a HEAD is a caller doing something this daemon
        // does not offer, which is a fact about the caller and not a fault in
        // the instance. It is worth seeing when somebody is debugging why
        // their probe gets a 405, and worth nothing the rest of the time.
        let path = request.uri().path();
        {
            let (event, message) = (
                &"head_refused",
                format_args!("HEAD refused — this daemon serves no HEAD route"),
            );
            tracing::debug!(message, path, event);
        };
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    next.run(request).await
}
