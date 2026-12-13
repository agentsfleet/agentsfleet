//! Remote MCP probe histogram (daemon) and connect/call forwarding hooks (runner).

use core::time::Duration;
use std::sync::OnceLock;

use opentelemetry::KeyValue;
use opentelemetry::metrics::Histogram;

use crate::error::Result;
use crate::metrics::declared::mcp as declared;
use crate::metrics::instrument::Instruments;
use crate::metrics::label::mcp::McpOutcome;
use crate::producers::installed;
use crate::semconv;

/// The daemon MCP latency histogram claimed from the daemon census.
#[derive(Debug)]
pub struct Handles {
    probe: Histogram<f64>,
}

impl Handles {
    /// Claims the daemon MCP probe latency histogram declared in the census.
    ///
    /// # Errors
    ///
    /// Whatever [`Instruments`] refuses — see [`super::install`].
    pub(super) fn claim(instruments: &Instruments) -> Result<Self> {
        Ok(Self {
            probe: instruments.histogram_f64(&declared::MCP_PROBE_MS)?,
        })
    }
}

/// Where the runner telemetry layer receives MCP connect observations.
static CONNECT_ROUTE: OnceLock<fn(McpOutcome, Duration)> = OnceLock::new();

/// Where the runner telemetry layer receives MCP tool call observations.
static CALL_ROUTE: OnceLock<fn(McpOutcome, Duration)> = OnceLock::new();

/// Routes runner MCP connect latency recordings into `afr_telemetry`.
pub fn route_connect(route: fn(McpOutcome, Duration)) -> bool {
    CONNECT_ROUTE.set(route).is_ok()
}

/// Routes runner MCP tool call latency recordings into `afr_telemetry`.
pub fn route_call(route: fn(McpOutcome, Duration)) -> bool {
    CALL_ROUTE.set(route).is_ok()
}

/// Records daemon remote MCP server probe latency in milliseconds.
pub fn probe_observed(outcome: McpOutcome, elapsed: Duration) {
    if let Some(producers) = installed() {
        producers.mcp.probe.record(
            elapsed.as_secs_f64() * 1_000.0,
            &[KeyValue::new(semconv::LABEL_OUTCOME, outcome.as_str())],
        );
    }
}

/// Forwards runner MCP server connect and tool discovery latency to the installed route.
pub fn connect_observed(outcome: McpOutcome, elapsed: Duration) {
    if let Some(route) = CONNECT_ROUTE.get() {
        route(outcome, elapsed);
    }
}

/// Forwards runner MCP tool invocation latency to the installed route.
pub fn call_observed(outcome: McpOutcome, elapsed: Duration) {
    if let Some(route) = CALL_ROUTE.get() {
        route(outcome, elapsed);
    }
}
