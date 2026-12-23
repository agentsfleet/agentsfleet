//! Which API operations are tools, from the file `agentsfleetd mcp-tools`
//! writes. A test fails when it is out of date.

use std::sync::Arc;

use afd_auth::{Scope, ScopeSet};
use http::Method;
use rmcp::model::Tool;

use crate::route::Route;

pub(crate) const EMBEDDED: &str = include_str!("tools.json");

/// One tool as the file holds it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Declared {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) tool: Tool,
}

/// One tool, bound to the route that runs it.
#[derive(Debug, Clone)]
pub(super) struct Operation {
    pub(super) method: Method,
    pub(super) route: Route,
    pub(super) tool: Tool,
}

impl Operation {
    /// `None` when this API serves no such method and path.
    fn bind(declared: Declared) -> Option<Self> {
        let method: Method = declared.method.parse().ok()?;
        let route = Route::all().find(|route| {
            route.meta().template == declared.path
                && route.verbs().iter().any(|verb| verb.method() == method)
        })?;
        Some(Self {
            method,
            route,
            tool: declared.tool,
        })
    }

    /// The scopes any one of which lets a person use this tool.
    pub(super) fn required(&self) -> &'static [Scope] {
        self.route.meta().scopes.required(&self.method)
    }
}

/// Every tool this server offers.
#[derive(Debug, Clone)]
pub(super) struct Catalogue(Arc<[Operation]>);

impl Catalogue {
    /// The embedded file. `every_committed_tool_is_served` keeps an entry that
    /// names no route from being dropped here in silence.
    #[expect(
        clippy::expect_used,
        reason = "the file is part of the build, and every_committed_tool_is_served reads it"
    )]
    pub(super) fn embedded() -> Self {
        let declared: Vec<Declared> =
            serde_json::from_str(EMBEDDED).expect("the embedded tools parse");
        Self(declared.into_iter().filter_map(Operation::bind).collect())
    }

    pub(super) fn named(&self, name: &str) -> Option<&Operation> {
        self.0.iter().find(|operation| operation.tool.name == name)
    }

    /// The tools a person holding `scopes` may use.
    pub(super) fn offered(&self, scopes: ScopeSet) -> Vec<Tool> {
        self.0
            .iter()
            .filter(|operation| scopes.satisfies_any(operation.required()))
            .map(|operation| operation.tool.clone())
            .collect()
    }

    /// The routes the tools run through, each once.
    pub(super) fn routes(&self) -> impl Iterator<Item = Route> {
        Route::all().filter(|route| self.0.iter().any(|operation| operation.route == *route))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_committed_tool_is_served() {
        let names: Vec<_> = Catalogue::embedded()
            .0
            .iter()
            .map(|operation| operation.tool.name.clone())
            .collect();
        assert_eq!(
            names,
            [
                "get_fleet_turn",
                "list_fleet_turns",
                "list_fleets",
                "list_tenant_workspaces",
                "post_fleet_message",
            ]
        );
    }
}
