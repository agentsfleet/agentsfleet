//! Closed label sets for remote MCP latency histograms.

use super::closed_set;

closed_set! {
    /// Outcome of a remote MCP probe, connect, or tool call operation.
    McpOutcome {
        /// Remote MCP operation succeeded.
        Ok => "ok",
        /// Remote MCP operation failed or timed out.
        Failed => "failed",
    }
}
