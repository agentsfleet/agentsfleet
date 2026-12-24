//! The private router a tool call runs through, which no address reaches.
//!
//! Each route keeps the permission and ownership layers its own row declares, so
//! a tool is refused exactly where its route would refuse the same person.

use std::sync::Arc;

use afd_http::auth::AlreadyProven;
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::{from_fn, from_fn_with_state};

use super::{Serving, mount, owned, trace};
use crate::auth::{Gate, prove};
use crate::route::Route;

/// A router over `routes`, for a caller the endpoint's guard has proven.
///
/// No in-flight limit: the endpoint's own request holds a permit while the tool
/// runs, and a tool stops with its request (`Tools::call_tool`).
pub(crate) fn tools<D: Serving>(
    services: &Arc<D>,
    routes: impl Iterator<Item = Route>,
    max_request_body: usize,
) -> Router {
    let mut mounted = Router::new();
    let handlers = routes.filter_map(|route| {
        let handler = mount::handler_for::<D>(route, services, max_request_body)?;
        Some((route.meta(), handler))
    });
    for (meta, handler) in handlers {
        let handler = handler.layer(DefaultBodyLimit::max(max_request_body));
        let guarded = owned(handler, meta, services).layer(from_fn_with_state(
            Gate::new(AlreadyProven, meta),
            prove::<AlreadyProven>,
        ));
        mounted = mounted.route(meta.template, guarded);
    }
    mounted
        .route_layer(from_fn_with_state(
            Arc::clone(services),
            crate::telemetry::record::<D>,
        ))
        .route_layer(from_fn(trace::record))
        .with_state(Arc::clone(services))
        .layer(from_fn(afd_http::request_id::scope))
}
