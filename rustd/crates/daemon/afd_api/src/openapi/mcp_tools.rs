//! The MCP server's tools, generated from the document `openapi.json` is.
//!
//! An operation becomes a tool when its declaration carries [`MARK`]. The result
//! is committed as `src/mcp/tools.json`, which the daemon embeds.

use std::sync::Arc;

use rmcp::model::Tool;
use rmcp_openapi::{Error, Spec, ToolMetadata};
use serde_json::{Map, Value};

use crate::mcp::Declared;

/// The extension that marks an operation as a tool.
const MARK: &str = "x-mcp-tool";

/// The body format a tool sends.
const JSON: &str = "application/json";

/// An input the generator gives every `GET`. This API has none like it.
const UNSUPPORTED_INPUT: &str = "timeout_seconds";

/// The generated file, as committed.
///
/// # Errors
/// A marked operation the generator cannot read, or a tool that is not JSON.
pub fn render() -> Result<String, Error> {
    let mut text = serde_json::to_string_pretty(&sorted(serde_json::to_value(tools()?)?))?;
    text.push('\n');
    Ok(text)
}

/// Every marked operation as a tool, in name order.
fn tools() -> Result<Vec<Declared>, Error> {
    let mut document = serde_json::to_value(super::document())?;
    keep_marked(&mut document);
    let mut tools: Vec<Declared> = Spec::from_value(document)?
        .to_tool_metadata(None, false, false, false)?
        .into_iter()
        .map(declared)
        .collect();
    tools.sort_by(|one, two| one.tool.name.cmp(&two.tool.name));
    Ok(tools)
}

/// Leaves in `document` only the marked operations, each with a JSON body.
///
/// The generator prefers `multipart/form-data` where an operation takes both,
/// and an app has no files to put in one.
fn keep_marked(document: &mut Value) {
    let paths = document.get_mut("paths").and_then(Value::as_object_mut);
    let items = paths.into_iter().flat_map(Map::values_mut);
    for item in items.filter_map(Value::as_object_mut) {
        item.retain(|_verb, operation| operation.get(MARK) == Some(&Value::Bool(true)));
        for operation in item.values_mut() {
            let content = operation
                .pointer_mut("/requestBody/content")
                .and_then(Value::as_object_mut);
            if let Some(content) = content {
                content.retain(|media_type, _schema| media_type == JSON);
            }
        }
    }
}

/// One generated tool. The output schema is left out, because an app that
/// checks results against it would reject every refusal.
fn declared(metadata: ToolMetadata) -> Declared {
    let annotations = metadata.generate_annotations();
    let mut inputs = metadata.parameters.as_object().cloned().unwrap_or_default();
    if let Some(properties) = inputs.get_mut("properties").and_then(Value::as_object_mut) {
        properties.remove(UNSUPPORTED_INPUT);
    }
    let mut tool = Tool::new(
        metadata.name,
        metadata.description.unwrap_or_default(),
        Arc::new(inputs),
    );
    tool.title = metadata.title;
    tool.annotations = annotations;
    Declared {
        method: metadata.method.to_ascii_uppercase(),
        path: metadata.path,
        tool,
    }
}

/// `value` with every object's keys in order, so that the file changes only
/// when the API does.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let mut fields: Vec<(String, Value)> = fields.into_iter().collect();
            fields.sort_by(|(one, _), (two, _)| one.cmp(two));
            Value::Object(
                fields
                    .into_iter()
                    .map(|(name, field)| (name, sorted(field)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        scalar => scalar,
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "test target: an unmet precondition should fail the test loudly"
    )]

    use std::collections::BTreeSet;

    use afd_auth::scope_grant::MCP_GRANT_SCOPES;
    use http::Method;

    use super::*;
    use crate::mcp::EMBEDDED;
    use crate::route::Route;

    /// What rewrites [`EMBEDDED`], run from `rustd/`.
    const REGENERATE: &str = "cargo run -q -p agentsfleetd --features openapi -- --no-banner \
                              mcp-tools > /tmp/tools.json && cp /tmp/tools.json \
                              crates/daemon/afd_api/src/mcp/tools.json";

    /// Every tool and the operation it is, written out so that a mark added to an
    /// operation by mistake does not become a tool unnoticed.
    const TOOLS: [[&str; 3]; 5] = [
        [
            "get_fleet_turn",
            "GET",
            "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}",
        ],
        [
            "list_fleet_turns",
            "GET",
            "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns",
        ],
        ["list_fleets", "GET", "/v1/workspaces/{workspace_id}/fleets"],
        ["list_tenant_workspaces", "GET", "/v1/tenants/me/workspaces"],
        [
            "post_fleet_message",
            "POST",
            "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages",
        ],
    ];

    #[test]
    fn the_committed_tools_are_current() {
        let generated = render().expect("the marked operations generate");
        assert!(
            generated == EMBEDDED,
            "the API's tools changed; from rustd/, run: {REGENERATE}"
        );

        let committed: Vec<Value> = serde_json::from_str(EMBEDDED).expect("the file is JSON");
        let named: Vec<_> = committed
            .iter()
            .map(|entry| {
                ["/tool/name", "/method", "/path"]
                    .map(|at| entry.pointer(at).and_then(Value::as_str))
            })
            .collect();
        assert_eq!(named, TOOLS.map(|tool| tool.map(Some)));
    }

    /// An app can be granted every scope a tool needs, and none that no tool does.
    #[test]
    fn the_tools_need_exactly_the_scopes_an_app_can_be_granted() {
        let needed: BTreeSet<&str> = TOOLS
            .iter()
            .flat_map(|[_name, method, path]| {
                let route = Route::all()
                    .find(|route| route.meta().template == *path)
                    .expect("a tool's path is a route");
                let method: Method = method.parse().expect("a tool's method is one");
                route.meta().scopes.required(&method)
            })
            .map(|scope| scope.wire())
            .collect();
        assert_eq!(
            needed,
            MCP_GRANT_SCOPES.iter().map(|scope| scope.wire()).collect()
        );
    }
}
