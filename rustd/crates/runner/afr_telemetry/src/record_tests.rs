use std::time::Duration;

use af_observability::metrics::label::http::{DiscardReason, Signal};
use af_observability::metrics::label::mcp::McpOutcome;

use af_providers::observe::labels::{
    DecisionOutcome, DecisionProvider, DecisionPurpose, Provider, RetryReason,
};

use crate::labels::{
    FrameDrop, PushFailure, SandboxPark, SandboxStart, Tool, ToolOutcome, TurnOutcome,
};
use crate::testing::{Recorded, Tally, scoped};

fn expected_scoped_recordings(anthropic: Provider, tool: Tool, elapsed: Duration) -> Vec<Recorded> {
    vec![
        Recorded::Turn(anthropic, TurnOutcome::Completed, elapsed),
        Recorded::Retry(anthropic, RetryReason::Transport),
        Recorded::Decision(
            DecisionProvider::Openai,
            DecisionPurpose::Goal,
            DecisionOutcome::Timeout,
            elapsed,
        ),
        Recorded::SandboxStart(SandboxStart::Failed, elapsed),
        Recorded::FramesDropped(FrameDrop::PostFailed, 4),
        Recorded::PushFailed(PushFailure::Refused),
        Recorded::ToolCall(tool, ToolOutcome::Interrupted, elapsed),
        Recorded::OutOfMemory,
        Recorded::PidsLimitHit,
        Recorded::SandboxPark(SandboxPark::ThawFailed),
        Recorded::SpansSuppressed(2),
        Recorded::ExportDiscarded(Signal::Traces, DiscardReason::ExportRejected, 5),
        Recorded::McpConnect(McpOutcome::Ok, elapsed),
        Recorded::McpCall(McpOutcome::Failed, elapsed),
    ]
}

/// A scoped future's measurements reach its own recorder, each through
/// the free function its producer calls, the provider's port included;
/// outside the scope they do not.
#[tokio::test]
async fn a_scoped_future_records_into_its_own_recorder() {
    let (tally, received) = Tally::new();
    let elapsed = Duration::from_millis(3);
    let anthropic = Provider::of("anthropic");
    let tool = Tool::of("file_read");

    scoped(tally, async {
        super::turn(anthropic, TurnOutcome::Completed, elapsed);
        af_providers::observe::retry(anthropic, RetryReason::Transport);
        af_providers::observe::decision(
            DecisionProvider::Openai,
            DecisionPurpose::Goal,
            DecisionOutcome::Timeout,
            elapsed,
        );
        super::sandbox_start(SandboxStart::Failed, elapsed);
        super::frames_dropped(FrameDrop::PostFailed, 4);
        super::push_failed(PushFailure::Refused);
        super::tool_call(tool, ToolOutcome::Interrupted, elapsed);
        super::out_of_memory();
        super::pids_limit_hit();
        super::sandbox_park(SandboxPark::ThawFailed);
        super::spans_suppressed(2);
        super::export_discarded(Signal::Traces, DiscardReason::ExportRejected, 5);
        super::mcp_connect(McpOutcome::Ok, elapsed);
        super::mcp_call(McpOutcome::Failed, elapsed);
    })
    .await;
    super::push_failed(PushFailure::Internal);

    let recorded: Vec<Recorded> = received.try_iter().collect();
    assert_eq!(
        recorded,
        expected_scoped_recordings(anthropic, tool, elapsed),
        "everything inside the scope, and the push after it went elsewhere"
    );
}

/// A loss the shared counting wrappers report reaches this crate's
/// recorder once the route is set, and every route call agrees.
#[tokio::test]
async fn a_shared_wrappers_loss_reaches_the_runner_recorder() {
    let _first = super::route_export_losses();
    assert!(
        !super::route_export_losses(),
        "the route is set once; a second call changes nothing"
    );
    let (tally, received) = Tally::new();

    scoped(tally, async {
        af_observability::producers::http::export_discarded(
            Signal::Metrics,
            DiscardReason::ExportUncertain,
            3,
        );
    })
    .await;

    assert_eq!(
        received.try_iter().collect::<Vec<_>>(),
        vec![Recorded::ExportDiscarded(
            Signal::Metrics,
            DiscardReason::ExportUncertain,
            3
        )]
    );
}

/// MCP connect and tool call measurements from `afr_tools` reach this
/// crate's recorder once routed.
#[tokio::test]
async fn shared_mcp_observations_reach_the_runner_recorder() {
    let _first = super::route_mcp_observations();
    assert!(
        !super::route_mcp_observations(),
        "the MCP routes are set once; a second call changes nothing"
    );
    let (tally, received) = Tally::new();
    let connect_elapsed = Duration::from_millis(14);
    let call_elapsed = Duration::from_millis(27);

    scoped(tally, async {
        af_observability::producers::mcp::connect_observed(McpOutcome::Ok, connect_elapsed);
        af_observability::producers::mcp::call_observed(McpOutcome::Failed, call_elapsed);
    })
    .await;

    assert_eq!(
        received.try_iter().collect::<Vec<_>>(),
        vec![
            Recorded::McpConnect(McpOutcome::Ok, connect_elapsed),
            Recorded::McpCall(McpOutcome::Failed, call_elapsed),
        ]
    );
}
