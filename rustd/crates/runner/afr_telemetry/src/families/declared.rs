//! Every instrument the runner declares: its wire name and kind.

use af_observability::metrics::family::{CounterKind, Declared, HistogramKind};

/// Individual provider stream duration, attributed to a catalogue model.
pub const MODEL_CALL_DURATION: Declared<HistogramKind> =
    Declared::new("agentsfleet_runner_model_call_duration_seconds");

/// First nonempty text for a provider stream, absent if it produced none.
pub const MODEL_FIRST_TOKEN: Declared<HistogramKind> =
    Declared::new("agentsfleet_runner_model_first_token_duration_seconds");

/// Model turn wall time, by provider and outcome.
pub const PROVIDER_TURN_DURATION: Declared<HistogramKind> =
    Declared::new("agentsfleet_runner_provider_turn_duration_seconds");

/// Turn sends retried, by provider and reason.
pub const PROVIDER_RETRIES: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_provider_retries_total");

/// Time to a sandbox whose guest agent answers, by outcome.
pub const SANDBOX_START_DURATION: Declared<HistogramKind> =
    Declared::new("agentsfleet_runner_sandbox_start_duration_seconds");

/// How long a sandbox tool call waited for its run's build, by outcome.
pub const SANDBOX_WAIT_DURATION: Declared<HistogramKind> =
    Declared::new("agentsfleet_runner_sandbox_wait_duration_seconds");

/// Time to release a sandbox's disk after its report, by outcome.
pub const SANDBOX_RELEASE_DURATION: Declared<HistogramKind> =
    Declared::new("agentsfleet_runner_sandbox_release_duration_seconds");

/// Live-tail frames lost on the runner, by reason.
pub const ACTIVITY_FRAMES_DROPPED: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_activity_frames_dropped_total");

/// Memory pushes that did not land, by reason.
pub const MEMORY_PUSH_FAILURES: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_memory_push_failures_total");

/// Tool call wall time, by tool and outcome.
pub const TOOL_CALL_DURATION: Declared<HistogramKind> =
    Declared::new("agentsfleet_runner_tool_call_duration_seconds");

/// Tenant processes the kernel killed for memory inside a sandbox.
pub const TOOL_OUT_OF_MEMORY: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_tool_out_of_memory_total");

/// Runs whose tenant processes had forks refused at the sandbox's process
/// cap.
pub const SANDBOX_PIDS_LIMIT_HITS: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_sandbox_pids_limit_hits_total");

/// Run sandbox builds, by how each ended.
pub const SANDBOX_BUILDS: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_sandbox_builds_total");

/// Sandboxes parked between a fleet's runs, by what became of them.
pub const SANDBOX_PARKS: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_sandbox_parks_total");

/// Spans the span budget shed.
pub const SPANS_SUPPRESSED: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_spans_suppressed_total");

/// Telemetry the export lost before the collector took it, by signal and
/// reason.
pub const OTLP_ENTRIES_DISCARDED: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_otlp_entries_discarded_total");

/// Native decision evaluations, including denied preflight and cancellation.
pub const DECISION_EVALUATIONS: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_decision_evaluations_total");

/// Total bounded evaluation time, independently of coding-model turns.
pub const DECISION_DURATION: Declared<HistogramKind> =
    Declared::new("agentsfleet_runner_decision_duration_seconds");

/// Provider-reported prompt and completion tokens.
pub const MODEL_TOKENS: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_model_tokens_total");

/// Cache-read subset of prompt tokens.
pub const MODEL_CACHE_READ: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_model_cache_read_tokens_total");

/// Cache-write subset of prompt tokens.
pub const MODEL_CACHE_WRITE: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_model_cache_write_tokens_total");

/// Inline windows and load fallback choices, counted once per working run.
pub const MEMORY_SOURCES: Declared<CounterKind> =
    Declared::new("agentsfleet_runner_memory_sources_total");

/// Auto-backgrounded commands counted by daemon flag and closed exit kind.
pub const BACKGROUND_PROCESSES: Declared<CounterKind> =
    Declared::new("agentsfleet_background_processes_total");

/// Packed checkpoint bundles committed, by tier.
pub const CHECKPOINT_BUNDLES: Declared<CounterKind> =
    Declared::new("agentsfleet_checkpoint_bundles_total");

/// Files packed per committed checkpoint bundle, by tier.
pub const CHECKPOINT_BUNDLE_FILES: Declared<HistogramKind> =
    Declared::new("agentsfleet_checkpoint_bundle_files");

/// Build-cache entries trimmed deterministically during capture, by reason.
pub const CHECKPOINT_CACHE_TRIMMED: Declared<CounterKind> =
    Declared::new("agentsfleet_checkpoint_cache_trimmed_total");

/// Remote MCP server connect and tool discovery latency in milliseconds.
pub const MCP_CONNECT_MS: Declared<HistogramKind> = Declared::new("agentsfleet.mcp.connect_ms");

/// Remote MCP tool call latency in milliseconds.
pub const MCP_CALL_MS: Declared<HistogramKind> = Declared::new("agentsfleet.mcp.call_ms");
