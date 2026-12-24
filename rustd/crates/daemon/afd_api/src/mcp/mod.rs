//! The Model Context Protocol (MCP) server AI apps connect to.
//!
//! A tool is one of this API's own operations, listed in a generated file. A
//! call becomes the request that operation expects and runs through its own
//! permission check, ownership check and handler.

mod call;
mod catalogue;
pub(crate) mod discovery;
pub(crate) mod endpoint;
mod message;
mod tools;

use std::sync::Arc;

use axum::Extension;
use axum::routing::{MethodRouter, get, post};

use crate::route::McpRoute;
use crate::router::Serving;

#[cfg(feature = "openapi")]
pub(crate) use self::catalogue::Declared;
#[cfg(all(test, feature = "openapi"))]
pub(crate) use self::catalogue::EMBEDDED;

/// The product's name, as an app shows it.
const PRODUCT: &str = "agentsfleet";

/// The mount for `route`, or `None` in a deployment that serves no MCP server.
pub(crate) fn handler_for<D: Serving>(
    route: McpRoute,
    services: &Arc<D>,
    max_request_body: usize,
) -> Option<MethodRouter<Arc<D>>> {
    let config = services.mcp()?;
    let published = Extension(Arc::new(config.clone()));
    Some(match route {
        McpRoute::Endpoint => {
            let server = endpoint::Server::new(config, services, max_request_body);
            post(endpoint::call).layer(Extension(server))
        }
        McpRoute::Discovery => get(discovery::at_resource).layer(published),
        McpRoute::DiscoveryRoot => get(discovery::at_root).layer(published),
    })
}
