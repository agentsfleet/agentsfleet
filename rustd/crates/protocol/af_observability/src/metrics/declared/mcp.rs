//! Daemon remote MCP server probe latency family.

use crate::metrics::family::{Declared, HistogramKind};

/// Remote MCP server probe (`initialize` + `tools/list`) latency in milliseconds.
pub const MCP_PROBE_MS: Declared<HistogramKind> = Declared::new("agentsfleet.mcp.probe_ms");
