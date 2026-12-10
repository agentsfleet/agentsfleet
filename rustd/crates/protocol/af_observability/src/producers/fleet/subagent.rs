//! Recording entry points for cross-turn async subagent counters.

use opentelemetry::KeyValue;

use crate::metrics::label::subagent::{
    SubagentDepth, SubagentInvokeOutcome, SubagentMessageDirection, SubagentWorkspaceMode,
};
use crate::producers::installed;
use crate::semconv;

/// Records one cross-turn subagent invocation attempt by workspace mode, depth, and outcome.
pub fn invoked(
    workspace_mode: SubagentWorkspaceMode,
    depth: SubagentDepth,
    outcome: SubagentInvokeOutcome,
) {
    if let Some(producers) = installed() {
        producers.fleet.subagents_invoked.add(
            1,
            &[
                KeyValue::new(semconv::LABEL_WORKSPACE_MODE, workspace_mode.as_str()),
                KeyValue::new(semconv::LABEL_DEPTH, depth.as_str()),
                KeyValue::new(semconv::LABEL_OUTCOME, outcome.as_str()),
            ],
        );
    }
}

/// Records one admitted cross-lane subagent message by routing direction.
pub fn messaged(direction: SubagentMessageDirection) {
    if let Some(producers) = installed() {
        producers.fleet.subagent_messages.add(
            1,
            &[KeyValue::new(semconv::LABEL_DIRECTION, direction.as_str())],
        );
    }
}
