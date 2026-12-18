//! A tool as the model is offered it.

use serde_json::Value;

/// One tool as the model is offered it: provider-neutral, so each wire maps
/// it onto its own function-calling shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolSpec<'a> {
    /// The name the model calls it by.
    pub name: &'a str,
    /// What the tool does, as the model reads it.
    pub description: &'a str,
    /// The arguments' JSON Schema.
    pub parameters: &'a Value,
}
