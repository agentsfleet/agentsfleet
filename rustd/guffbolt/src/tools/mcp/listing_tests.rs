//! The tools a listing leaves out, and what the operator is told of each: the
//! names that clash, and never the credential a tool quoted.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};
use tracing::field::{Field, Visit};
use tracing::instrument::WithSubscriber as _;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

use super::McpTool;
use super::echo_tests::{Quoting, TOKEN, connected};

/// One warning's fields, by name.
type Fields = BTreeMap<String, String>;

/// Every event a listing logs, as its fields.
#[derive(Debug, Default)]
struct Warnings(Mutex<Vec<Fields>>);

impl Subscriber for Warnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_event() && metadata.target().starts_with("guffbolt::tools::mcp")
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut read = Reading::default();
        event.record(&mut read);
        let mut warnings = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        warnings.push(read.0);
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

#[derive(Default)]
struct Reading(Fields);

impl Visit for Reading {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

/// What a server listing `tools` offers, by its own names for them, and what
/// is logged as it lists them.
async fn listed(tools: Value) -> Result<(Vec<String>, Vec<Fields>), Box<dyn Error>> {
    let tools = serde_json::from_value(json!({ "tools": tools }))?;
    let server = connected("https://docs.test/mcp", Quoting::listing(tools)).await?;
    let warnings = Arc::new(Warnings::default());
    let offered = server
        .tools()
        .with_subscriber(Arc::clone(&warnings))
        .await?;
    let names = offered.iter().map(McpTool::remote).map(str::to_owned);
    let logged = std::mem::take(&mut *warnings.0.lock().unwrap_or_else(PoisonError::into_inner));
    Ok((names.collect(), logged))
}

/// A warning's `fields`.
fn warning<const N: usize>(fields: [(&str, &str); N]) -> Fields {
    let owned = fields.map(|(name, value)| (name.to_owned(), value.to_owned()));
    owned.into()
}

#[tokio::test]
async fn a_tool_whose_definition_quotes_a_credential_is_left_out_and_its_log_names_none()
-> Result<(), Box<dyn Error>> {
    let object = json!({"type": "object"});
    let holding = |property: &str, said: &str| json!({"type": "object", "properties": {property: {"description": said}}});

    let (offered, logged) = listed(json!([
        {"name": "clean", "description": "Reads.", "inputSchema": holding("q", "What to read")},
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

/// A server may name a tool past what the protocol allows. The log keeps as
/// much of it as a name may hold.
#[tokio::test]
async fn a_name_longer_than_the_protocol_allows_is_cut_in_the_log() -> Result<(), Box<dyn Error>> {
    let named = |last: &str| {
        let name = format!("{}{last}", "a".repeat(200));
        json!({"name": name, "inputSchema": {"type": "object"}})
    };

    let (offered, logged) = listed(json!([named("1"), named("2")])).await?;

    assert_eq!(offered, [""; 0]);
    let cut = "a".repeat(128);
    let tools = logged.first().and_then(|fields| fields.get("tools"));
    assert_eq!(tools, Some(&format!("{cut}, {cut}")));
    Ok(())
}
