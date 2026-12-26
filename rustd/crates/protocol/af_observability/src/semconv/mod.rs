//! The attribute keys this daemon emits, spelled once.
//!
//! Spelled once because a key that differs by one character between two
//! emitters is two series in the backend, and nothing reports that as an
//! error.
//!
//! # What is here, and what deliberately is not
//!
//! Keys and the closed values a key is spelled WITH. Not family names — those
//! live in `metrics/census.tsv`, which is the single source of truth for
//! the export, and a second copy here would be a second thing to drift.
//!
//! Codes and attributes are still added as the milestone that emits them
//! lands. What arrives here now is exactly what the delivery span carries and
//! what the census's label columns name — everything else stays out until it
//! has a caller, because an unreferenced constant is dead code that looks like
//! coverage (RULE NDC).

pub mod provider;
mod runner_span;
mod verb;

pub use self::runner_span::*;
pub use self::verb::*;

#[cfg(test)]
mod tests;

/// The instrumentation scope, and the default `service.name`.
pub const SCOPE_NAME: &str = "agentsfleetd";

/// The namespace every signal from this product carries.
pub const SERVICE_NAMESPACE: &str = "agentsfleet";

/// Resource key for the namespace above.
pub const RESOURCE_SERVICE_NAMESPACE: &str = "service.namespace";

/// Resource key for the build a signal came from.
pub const RESOURCE_SERVICE_VERSION: &str = "service.version";

/// Resource key for WHICH replica a signal came from.
///
/// Emitted only when a deployment supplies one. A fabricated identity would
/// multiply every series by the replica count without being trustworthy, and
/// an absent one leaves replicas publishing cumulative sums under a single
/// series identity — which a store reads as counter resets.
pub const RESOURCE_SERVICE_INSTANCE_ID: &str = "service.instance.id";

/// The request method, upper-case, as OpenTelemetry spells it.
pub const ATTR_HTTP_REQUEST_METHOD: &str = "http.request.method";

/// The matched route TEMPLATE — never a concrete path.
///
/// This is the low-cardinality half of the contract. A real path carries
/// workspace, fleet and run identifiers, so exporting one would put tenant
/// identity into span attributes AND give the backend a distinct route value
/// per request, which is the same thing as having no route dimension at all.
pub const ATTR_HTTP_ROUTE: &str = "http.route";

/// The response status code.
pub const ATTR_HTTP_RESPONSE_STATUS_CODE: &str = "http.response.status_code";

// ---------------------------------------------------------------------------
// The delivery span's vocabulary
// ---------------------------------------------------------------------------

/// The span a settled control-plane delivery is recorded under.
///
/// A CUSTOM span, not a `GenAI` client span. The runner opens its own `GenAI`
/// spans under [`RUNNER_SCOPE_NAME`], but no trace context crosses the wire
/// between the two, so this process cannot honestly claim to be one half of a
/// distributed agent trace.
pub const SPAN_FLEET_DELIVERY: &str = "fleet.delivery";

/// The operation this process observes: one sandboxed agent invocation.
pub const OPERATION_INVOKE_AGENT: &str = "invoke_agent";

/// Which operation a signal describes.
pub const ATTR_OPERATION_NAME: &str = "gen_ai.operation.name";

/// The agent identity behind a run.
///
/// The FLEET, in this product: one fleet is one agent identity, which is why
/// nothing here carries a second identifier for the same fact.
pub const ATTR_AGENT_ID: &str = "gen_ai.agent.id";

/// The serving provider, using its standard spelling or a compiled public identity.
///
/// [`provider::normalize`] rejects arbitrary names and private endpoint URLs.
pub const ATTR_PROVIDER_NAME: &str = "gen_ai.provider.name";

/// The model a run was issued against, exactly as the catalogue spells it.
pub const ATTR_REQUEST_MODEL: &str = "gen_ai.request.model";

/// Prompt tokens for the whole run, cached input included.
pub const ATTR_USAGE_INPUT_TOKENS: &str = "gen_ai.usage.input_tokens";

/// Completion tokens for the whole run.
pub const ATTR_USAGE_OUTPUT_TOKENS: &str = "gen_ai.usage.output_tokens";

/// Prompt tokens a model turn read from the provider's cache.
pub const ATTR_USAGE_CACHE_READ_TOKENS: &str = "gen_ai.usage.cache_read.input_tokens";

/// Prompt tokens a model turn wrote to the provider's cache.
pub const ATTR_USAGE_CACHE_CREATION_TOKENS: &str = "gen_ai.usage.cache_creation.input_tokens";

/// Whether the sandbox was this platform's or the tenant's own.
pub const ATTR_EXECUTION_POSTURE: &str = "agentsfleet.execution.posture";

/// The workspace a run belongs to.
pub const ATTR_WORKSPACE_ID: &str = "agentsfleet.workspace.id";

/// The tenant whose wallet a run drew on.
pub const ATTR_TENANT_ID: &str = "agentsfleet.tenant.id";

/// The event a run executed.
pub const ATTR_TURN_ID: &str = "agentsfleet.turn.id";

/// Event creation to run issue, both instants on the run row.
pub const ATTR_DELIVERY_QUEUE_WAIT_MS: &str = "agentsfleet.delivery.queue_wait_ms";

/// The runner's memory read, when the run carried no window.
pub const ATTR_DELIVERY_MEMORY_MS: &str = "agentsfleet.delivery.memory_ms";

/// The model's turns, as the runner measured them.
pub const ATTR_DELIVERY_MODEL_MS: &str = "agentsfleet.delivery.model_ms";

/// The tools those turns called, as the runner measured them.
pub const ATTR_DELIVERY_TOOLS_MS: &str = "agentsfleet.delivery.tools_ms";

/// How long the run's sandbox calls waited on the build.
pub const ATTR_DELIVERY_SANDBOX_WAIT_MS: &str = "agentsfleet.delivery.sandbox_wait_ms";

/// The runner's park-or-destroy up to the start of its report post.
pub const ATTR_DELIVERY_SETTLE_MS: &str = "agentsfleet.delivery.settle_ms";

/// The report's receipt to the `turn_complete` publish, on this daemon.
pub const ATTR_DELIVERY_COMPLETE_MS: &str = "agentsfleet.delivery.complete_ms";

/// Which direction a token count is: prompt, or completion.
pub const ATTR_TOKEN_TYPE: &str = "gen_ai.token.type";

/// The coarse verdict on a run that did not finish cleanly.
///
/// Absent on success. The granular failure class stays off this key on
/// purpose: it multiplies the per-model series budget, and the durable event
/// row already carries it exactly.
pub const ATTR_ERROR_TYPE: &str = "error.type";

/// Every key the fleet-delivery span carries, in the order it writes them.
///
/// Declared rather than derived so the span's shape is a value a test can hold
/// against what the span actually emitted. A key added to the emitter and not
/// here — or here and not emitted — fails `the_delivery_span_carries_every_declared_key`.
pub const DELIVERY_SPAN_KEYS: &[&str] = &[
    ATTR_OPERATION_NAME,
    ATTR_AGENT_ID,
    ATTR_PROVIDER_NAME,
    ATTR_REQUEST_MODEL,
    ATTR_USAGE_INPUT_TOKENS,
    ATTR_USAGE_OUTPUT_TOKENS,
    ATTR_EXECUTION_POSTURE,
    ATTR_WORKSPACE_ID,
    ATTR_TENANT_ID,
    ATTR_TURN_ID,
    ATTR_DELIVERY_QUEUE_WAIT_MS,
    ATTR_DELIVERY_MEMORY_MS,
    ATTR_DELIVERY_MODEL_MS,
    ATTR_DELIVERY_TOOLS_MS,
    ATTR_DELIVERY_SANDBOX_WAIT_MS,
    ATTR_DELIVERY_SETTLE_MS,
    ATTR_DELIVERY_COMPLETE_MS,
];

// ---------------------------------------------------------------------------
// The census's label columns
// ---------------------------------------------------------------------------

/// Why something was refused, dropped, or suppressed.
pub const LABEL_REASON: &str = "reason";

/// Which of the three OTLP signals a measurement is about.
pub const LABEL_SIGNAL: &str = "signal";

/// Which attribute an omission was about, by its own wire key.
pub const LABEL_ATTRIBUTE: &str = "attribute";

/// The runner a measurement is attributed to, or the overflow bucket.
///
/// The one caller-supplied label value in the whole contract, which is why
/// [`crate::runner`] admits it against a fixed slot table before it is written.
pub const LABEL_RUNNER_ID: &str = "runner_id";

/// How an operation ended.
pub const LABEL_OUTCOME: &str = "outcome";

/// What caused a bus gap, from its closed cause set.
pub const LABEL_CAUSE: &str = "cause";

/// What triggered an outbound claim, from its closed set.
pub const LABEL_VIA: &str = "via";

/// The native runner connection protocol, from its closed transport set.
pub const LABEL_TRANSPORT: &str = "transport";

/// Platform web vendor contacted for a search or extract.
pub const LABEL_VENDOR: &str = "vendor";

/// Which bounded native operation produced a measurement.
pub const LABEL_OPERATION: &str = "operation";

/// Which library read surface a measurement is about.
pub const LABEL_SURFACE: &str = "surface";

/// Which stage of a library read a measurement times.
pub const LABEL_STAGE: &str = "stage";

/// Which kind of thread a timed turn ran on.
pub const LABEL_LANE: &str = "lane";

/// Which kind of thing a count is split by, where one family counts two
/// causes of the same event — a run started fresh or by reassignment.
pub const LABEL_KIND: &str = "kind";

/// Which of the run path's in-process caches a lookup asked.
pub const LABEL_CACHE: &str = "cache";

/// Which committed automatic quarantine transition a runner count records.
pub const LABEL_CHANGE: &str = "change";

/// Coarse bucket for the number of attempts affected by a host-connection reap.
pub const LABEL_ATTEMPTS_BUCKET: &str = "attempts_bucket";

/// Every label key the census's own columns name.
///
/// The vocabulary's completeness claim, and what
/// `every_census_label_resolves_to_a_constant` grades the census against in
/// both directions: a column with no constant here is a string literal about
/// to be written by hand, and a constant with no column is a key nothing
/// exports.
pub const CENSUS_LABEL_KEYS: &[&str] = &[
    ATTR_TOKEN_TYPE,
    ATTR_HTTP_ROUTE,
    ATTR_HTTP_REQUEST_METHOD,
    LABEL_ROLE,
    LABEL_STATE,
    LABEL_STATUS_CLASS,
    ATTR_REQUEST_MODEL,
    LABEL_REASON,
    LABEL_SIGNAL,
    LABEL_ATTRIBUTE,
    LABEL_RUNNER_ID,
    LABEL_OUTCOME,
    LABEL_CAUSE,
    LABEL_VIA,
    LABEL_TRANSPORT,
    LABEL_KEY_EXCHANGE,
    LABEL_OPERATION,
    LABEL_VENDOR,
    LABEL_SURFACE,
    LABEL_STAGE,
    LABEL_LANE,
    LABEL_KIND,
    ATTR_PROVIDER_NAME,
    LABEL_CACHE,
    LABEL_CHANGE,
    LABEL_TIMER_TYPE,
    LABEL_EXACT_TIMING,
    LABEL_ATTEMPTS_BUCKET,
    LABEL_WORKSPACE_MODE,
    LABEL_DEPTH,
    LABEL_DIRECTION,
    LABEL_BACKEND,
    LABEL_HTTP_STATUS_CLASS,
    LABEL_PROVIDER_CODE,
];

/// Role of a database connection pool.
pub const LABEL_ROLE: &str = "role";
/// Finite TLS key-agreement group selected by a native connection.
pub const LABEL_KEY_EXCHANGE: &str = "key_exchange";
/// A closed inventory or connection state.
pub const LABEL_STATE: &str = "state";
/// Bounded response class, including cancelled requests.
pub const LABEL_STATUS_CLASS: &str = "status_class";
/// Which kind of PostgreSQL timer the dispatcher resolved.
pub const LABEL_TIMER_TYPE: &str = "timer_type";
/// Whether a timer opted out of deterministic jitter (`true` or `false`).
pub const LABEL_EXACT_TIMING: &str = "exact_timing";
/// Workspace isolation mode chosen for a spawned subagent (`inherit`, `share`, `branch`).
pub const LABEL_WORKSPACE_MODE: &str = "workspace_mode";
/// Bounded nesting depth of a spawned subagent (`1` or `2`).
pub const LABEL_DEPTH: &str = "depth";
/// Routing direction of an inter-lane subagent message (`parent_to_child`, `child_to_parent`, `peer`).
pub const LABEL_DIRECTION: &str = "direction";
/// Closed semantic memory backend identifier (`pg_hybrid`, `pg_text`, `_other`).
pub const LABEL_BACKEND: &str = "backend";
/// Class of the HTTP status an upstream refused with (`4xx`, `5xx`, `none`).
pub const LABEL_HTTP_STATUS_CLASS: &str = "http_status_class";
/// Closed reason an upstream model provider refused with.
pub const LABEL_PROVIDER_CODE: &str = "provider_code";
