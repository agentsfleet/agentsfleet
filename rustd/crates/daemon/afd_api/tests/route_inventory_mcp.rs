//! The MCP server's addresses, written out rather than read from the table.
//!
//! Beside `route_inventory.rs` and for its reason: a list derived from the enum
//! would agree with any enum. These three sit outside `/v1`, so neither family
//! that suite walks holds them.
#![cfg(feature = "test-util")]

use afd_http::route::{Guard, McpRoute, Route, Verb};
use http::StatusCode;

use crate::harness::{self, Fleet};

/// Every address, the one method it answers, and what a caller must present.
const INVENTORY: [(&str, Verb, Guard); 3] = [
    ("/mcp", Verb::Post, Guard::McpBearer),
    (
        "/.well-known/oauth-protected-resource/mcp",
        Verb::Get,
        Guard::Open,
    ),
    (
        "/.well-known/oauth-protected-resource",
        Verb::Get,
        Guard::Open,
    ),
];

#[test]
fn the_mcp_server_has_exactly_these_addresses() {
    let tabled: Vec<(&str, &[Verb], Guard)> = McpRoute::ALL
        .iter()
        .map(|route| {
            let meta = route.meta();
            (meta.template, route.verbs(), meta.guard)
        })
        .collect();
    let expected: Vec<(&str, &[Verb], Guard)> = INVENTORY
        .iter()
        .map(|(path, verb, guard)| (*path, std::slice::from_ref(verb), *guard))
        .collect();
    assert_eq!(tabled, expected);

    let guarded = Route::all()
        .filter(|route| route.meta().guard == Guard::McpBearer)
        .count();
    assert_eq!(guarded, 1, "only the endpoint takes an app's token");
}

/// A deployment that names no address for the server serves none of it.
#[tokio::test]
async fn an_unset_resource_mounts_no_mcp_route() {
    let with = Fleet::new().router();
    let without = Fleet::new().without_mcp().router();
    for (path, verb, _guard) in INVENTORY {
        let method = verb.method();
        let served = harness::send(&with, method.clone(), path, None, "").await;
        assert_ne!(served.status(), StatusCode::NOT_FOUND, "{path} is served");
        let absent = harness::send(&without, method, path, None, "").await;
        assert_eq!(absent.status(), StatusCode::NOT_FOUND, "{path} is not");
    }
}
