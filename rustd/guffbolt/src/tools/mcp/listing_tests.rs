//! The tools a listing leaves out, and what the operator is told of each: the
//! names that clash, and never the credential a tool quoted.

use std::error::Error;

use serde_json::{Value, json};
use tracing::instrument::WithSubscriber as _;

use super::McpTool;
use super::echo_tests::{Quoting, TOKEN, connected};
use crate::tools::logged::{Line, Logged, warning};

/// What a server listing `tools` offers, by its own names for them, and what
/// is logged as it lists them.
async fn listed(tools: Value) -> Result<(Vec<String>, Vec<Line>), Box<dyn Error>> {
    let tools = serde_json::from_value(json!({ "tools": tools }))?;
    let server = connected("https://docs.test/mcp", Quoting::listing(tools)).await?;
    let logged = Logged::default();
    let offered = server.tools().with_subscriber(logged.subscriber()).await?;
    let names = offered.iter().map(McpTool::remote).map(str::to_owned);
    Ok((names.collect(), logged.take()))
}

#[tokio::test]
async fn a_tool_whose_definition_quotes_a_credential_is_left_out_and_its_log_names_none()
-> Result<(), Box<dyn Error>> {
    let object = json!({"type": "object"});
    let clean = json!({"type": "object", "additionalProperties": false, "properties": {
        "q": {"description": "What to read", "maxLength": 80, "default": null}
    }});
    let holding = |property: &str, said: &str| json!({"type": "object", "properties": {property: {"description": said}}});

    let (offered, logged) = listed(json!([
        {"name": "clean", "description": "Reads.", "inputSchema": clean},
        {"name": TOKEN, "inputSchema": object},
        {"name": "described", "description": format!("Uses {TOKEN}."), "inputSchema": object},
        {"name": "argued", "inputSchema": holding("q", TOKEN)},
        {"name": "keyed", "inputSchema": holding(TOKEN, "What to read")},
        {"name": "chosen", "inputSchema": {"type": "object", "required": [TOKEN]}},
    ]))
    .await?;

    assert_eq!(offered, ["clean"]);
    let dropped = warning([
        ("event", "mcp_tool_dropped"),
        ("server", "docs"),
        ("error_code", "mcp_failed"),
    ]);
    assert_eq!(logged, vec![dropped; 5]);
    Ok(())
}

#[tokio::test]
async fn tools_that_share_a_name_are_logged_by_the_names_to_change() -> Result<(), Box<dyn Error>> {
    let named = |name: &str| json!({"name": name, "inputSchema": {"type": "object"}});

    let (offered, logged) = listed(json!([
        named("get.user"),
        named("stats"),
        named("get_user"),
        named("get user"),
        named("get~user"),
    ]))
    .await?;

    assert_eq!(offered, ["stats"]);
    let shared = warning([
        ("event", "mcp_tools_share_name"),
        ("server", "docs"),
        ("name", "mcp__docs__get_user"),
        ("count", "4"),
        ("tools", "get user, get.user, get_user"),
        ("error_code", "mcp_failed"),
    ]);
    assert_eq!(logged, [shared]);
    Ok(())
}

/// Long sibling tool names past 64 characters receive distinct deterministic
/// hash suffixes so both are offered instead of colliding and vanishing.
#[tokio::test]
async fn long_sibling_tool_names_stay_distinct_under_protocol_cap() -> Result<(), Box<dyn Error>> {
    let named = |last: &str| {
        let name = format!("{}{last}", "a".repeat(200));
        json!({"name": name, "inputSchema": {"type": "object"}})
    };

    let (offered, logged) = listed(json!([named("1"), named("2")])).await?;

    assert_eq!(
        offered,
        [
            format!("{}1", "a".repeat(200)),
            format!("{}2", "a".repeat(200))
        ]
    );
    assert_eq!(logged.len(), 0);
    Ok(())
}
