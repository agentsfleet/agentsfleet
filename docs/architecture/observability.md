---
type: explanation
audience: contributor
verified: 2026-12-20
executable: false
---

# Observability: where each signal goes, and what bounds it

> Read this when a run stalls, a chart looks wrong or you need to add a log, trace or metric.
> See [the index](./README.md) and [product analytics](./product_analytics.md).

## What it is

For `agentsfleet` operational issues, use Grafana to investigate failures and latency. Use PostHog to understand feature use and Postgres to verify charges.

| Path | Carries | Lands in | Reader |
|---|---|---|---|
| OpenTelemetry Protocol (OTLP) push | logs, traces and metrics | a collector, then Loki, Tempo and Mimir in Grafana Cloud | operators |
| PostHog | product events | PostHog | product analytics |
| Postgres | usage lines and balances | the `billing` schema | money and exact cost |

| Fact | Value | Where |
|---|---|---|
| Daemon metric families | every exported name declared once | `rustd/crates/protocol/af_observability/src/metrics/census.tsv` |
| Runner metric families | declared apart from the daemon's | `rustd/crates/runner/afr_telemetry/src/families/census.tsv` |
| Daemon collectors | `otelcol-dev` and `otelcol-prod`, one Fly app per environment | `deploy/fly/otelcol-{dev,prod}/` |
| Runner collector | its own, on the bare-metal host | `deploy/baremetal/otelcol-runner.{yml,nft,service}` |
| Pull endpoint | none; the daemon pushes and nothing scrapes it | `agentsfleetd`'s `preflight/otlp` module |
| Loss policy | a full queue drops, never blocks a request; one export attempt | `af_otlp`'s pipelines module |
| Tenant identity on metrics | never | exact cost is a Postgres query |

```text
BARE-METAL HOST
  agentsfleet-runner
    ├─ logfmt on stderr ───────────────► host log store (stays on the host)
    ├─ spans + runner families ── OTLP ─► runner collector ──► Grafana Cloud
    └─ heartbeat / usage / report ─────► agentsfleetd (runner stream)

FLY
  agentsfleetd
    ├─ metric families ─┐
    ├─ spans ───────────┼─ OTLP ──► otelcol-{env} ──► Loki · Tempo · Mimir
    ├─ logs (+ stderr) ─┘           (holds the vendor credential)
    └─ product events ──────────────► PostHog
```

## Why it exists

A customer's network can prevent the daemon from connecting directly to a runner. The runner includes a small set of measurements in the requests it already sends. The daemon exports these measurements.

Raw runner logs stay on the host. A noisy run therefore cannot flood the daemon with log traffic.

The daemon sends telemetry to one endpoint set by `OTEL_EXPORTER_OTLP_*`. The collector holds the vendor credential and routes each signal, so changing destinations requires only a collector configuration change. Runners hold no telemetry credentials.

## How it behaves

### Signal routing

| Signal | Producer | Path | Bound and loss |
|---|---|---|---|
| Daemon logs | `tracing` events in `agentsfleetd` | stderr, and OTLP to Loki when configured | the batch log queue, 2,048 records; a full queue drops |
| Daemon metrics | census families | one OTLP push every 60 s | each family's census ceiling |
| Daemon traces | HTTP requests and settled deliveries | OTLP to Tempo | the 2,048-span batch queue; drops past it are not counted |
| Per-runner facts | `agentsfleetd`, from accepted runner verbs | the daemon's OTLP push | 4,096 runner slots |
| Runner families | `afr_telemetry`, for facts no verb carries | OTLP to the runner collector | closed label sets |
| Runner traces | the runner's four span kinds | OTLP to the runner collector | 128 spans a second for the whole runner |
| Runner logs | logfmt on stderr | the host's log store only | host disk policy |
| Product events | the daemon and the dashboard | PostHog | see [product analytics](./product_analytics.md) |

### Metric families

A metric family groups measurements that share a name and a set of labels. To add a daemon metric, start with one row in `census.tsv`.

Specify the exported name, kind, numeric type, unit, labels and histogram boundaries. Include the measurement interval type, maximum number of time series and guidance for operators.

Create a `Declared<Kind>` constant for the metric. Use that `Declared` value to request an instrument from `Instruments` in `af_observability`, then add a call to record the measurement. If the requested kind or numeric type differs from the census, startup fails.

The code builds the metric registry from the census. `test_metric_family_registry_parity` checks for missing or extra entries. If `every_census_family_has_a_producer` fails, look for a declared metric that no code records.

Runtime metrics start with `agentsfleet_`. Cost metrics use standard OpenTelemetry generative AI (GenAI) names such as `gen_ai.invoke_agent.duration` when the measurement matches the standard.

Use the operator playbook to apply and check the Grafana dashboards and alerts in `playbooks/operations/observability/assets/`.

### Labels

Most labels take only the values that `af_observability` defines at build time. These include `agentsfleet.execution.posture`, `gen_ai.token.type` and the library read labels `surface` and `stage`. The following exceptions can take additional values at runtime.

| Label | Allowed values | At the limit |
|---|---|---|
| `runner_id` | at most 4,096 exact values | counters merge into `_other`; gauges drop |
| `gen_ai.request.model` | the run's catalogue model | past the SDK's 2,000 series per stream, new values fold into `otel.metric.overflow` |
| `gen_ai.provider.name` | canonical names plus the compiled catalogue's public providers | a private name omits the attribute and counts `agentsfleet_otel_attribute_omitted_total` |

Keep workspace and tenant identifiers out of metrics. Each combination of labels creates a time series, and a single process cannot limit the total across replicas and restarts. Use identifiers on individual trace spans to match events.

For the exact charges on a run, look up its `run_id` in [`billing.usage_events`](../../rustd/crates/daemon/afd_db/schema/20261108124600_billing_usage_events.sql).
Sum `charged_nanos` by `workspace_id` or `model` for costs in nanodollars.

### Per-runner facts

The daemon keeps four metrics per runner in a table with 4,096 slots, indexed by `runner_id`. Writers hold a read lock while updating atomic counters. The exporter reads only this table in memory, avoiding a Postgres query.

A daemon restart clears the table. Treat the drop as a counter reset. Gauges recover within one heartbeat.

| Family | Across N daemon replicas |
|---|---|
| `agentsfleet_runner_runs_total` | `sum by (runner_id)`, exact |
| `agentsfleet_runner_failures_total` | `sum by (runner_id)`, exact |
| `agentsfleet_runner_last_seen_seconds` | `min by (runner_id)`, exact |
| `agentsfleet_runner_active_runs` | `sum by (runner_id)`, approximate |

Different daemon replicas can handle requests from the same runner. Each replica reports only the activity it saw. Treat `active_runs` as an estimate because one replica may assign a run and another may record its release.

### Traces

A span records the time an operation took. For each matching HTTP request, `agentsfleetd` starts a new trace with an `http.server.request` span. It records the route template, method and status in `afd_api`'s `router/trace.rs`.

The daemon ignores `traceparent`, so an incoming trace identifier won't lead you to this span. Look for runner heartbeats on the [runner stream](runner_protocol.md#host-connection-heartbeat-and-streaming-usage) every 15 seconds by default.

| Span | Starts | Stages or attributes |
|---|---|---|
| `fleet.delivery` | at the turn's creation | ends at the `turn_complete` publish; `queue_wait_ms`, `complete_ms`, plus the runner's `memory_ms`, `model_ms`, `tools_ms`, `sandbox_wait_ms` and `settle_ms` |
| `fleet.steer` | a message is written | `admit`, `announce` |
| `fleet.assign` | an assignment pass | `select`, `admit`, `issue`, `encode`, `send` |
| `fleet.report` | a report arrives | `load`, `prepare`, `capture`, `commit`, `announce`, `ack` |
| `fleet.load`, `fleet.capture` | a memory read or write | `fence`, then `memory_read` or `memory_write` |

To match operations across traces, use `agentsfleet.turn.id` and `gen_ai.agent.id`. Each `agentsfleet.<verb>.<stage>_ms` value measures milliseconds since the previous step (`af_observability`'s `semconv::verb`). An assignment that finds no work reaches no step and produces no span.

The runner starts a separate trace for each run. Its root span, `runner.run`, records elapsed time for each completed segment as `agentsfleet.runner.<segment>_ms`. The other span types are `invoke_agent`, `chat` and `execute_tool`.

Tool spans use published tool names. If a model invents a name, the runner exports `_other` to keep that name on the host.

A run's trace leaves out the runner stream's own operations. Each frame a run sends waits for message memory, and those waits would use up the spans of that second.

The runner logs its stream operations at debug level only. `agentsfleet_runner_stream_operation_seconds` holds the daemon's side of the stream.

The runner keeps at most 128 spans a second across its runs, however long a run is. It always keeps the root span (`afr_telemetry`'s `budget` module). Dropping a span drops its children too, and `agentsfleet_runner_spans_suppressed_total` counts each missing span.

### The chat path's signals

To trace a test that stopped mid-run, start with the turn identifier.

1. Search the daemon logs for `runner_run_issued` with that `agentsfleet_turn_id`. Record the `runner_id` and `run_id` for each attempt.
2. On the corresponding runner host, search for that `run_id`. Look for `run_completed`, `run_stopped` or `run_failed`.
3. For `run_failed`, read `class` and `detail`. For the test command and its output, check the [turn's tool records](thread_model.md#loopsitems).

If you find no assignment, check the daemon logs for `fleet_steer_failed` and `turn_wake_ring_failed`. For a delayed assignment, check `queue_wait_ms` when present. If the run received more input, compare `folds_assigned` with `folds_settled`.

If the runner finished but chat shows no result, look for `report_settled`, `completion_published` and `memory_capture_failed`. For a runner that stopped taking work, check `runner_cordoned` and `runner_cordon_lifted`.

See `census.tsv` for metrics and [Traces](#traces) for timing. The `delivery_stage` family exports `agentsfleet_fleet_delivery_stage_seconds`. Find its `stage` and `lane` labels in `af_observability`'s `metrics::label::fleet`.

For a chat's 95th and 99th percentiles (p95 and p99), read `event_to_complete` on `lane="chat"`. That lane holds every turn on the fleet's own thread: messages, webhooks and schedules.

Durable tasks run for minutes, so they report on `lane="task"`. The `model` and `tools` stages show how much of the run each took.

Semantic memory and remote Model Context Protocol (`MCP`) latency export in milliseconds under closed labels. The daemon exports `agentsfleet.memory.search_ms`, `agentsfleet.memory.ingest_ms` and `agentsfleet.mcp.probe_ms`.

`agentsfleet_memory_backend_degraded_total` counts each memory operation that fell back or failed, by operation, status class and provider reason. `agentsfleet_memory_unsaved_turns` is the number of settled turns still queued after a failed save.

`agentsfleet_memory_last_save_seconds` is the Unix time of the newest save that worked. `agentsfleet_memory_last_failed_save_seconds` is that of the newest save that failed and will be tried again. The memory alert fires while turns wait and the failure is the newer.

The provider can turn a key away, for no credit or a refused key. The daemon then holds back every call under that key for five minutes and sends one to ask again. Meanwhile, recall answers from Postgres text search and settled turns wait in `memory.ingest_jobs` without spending an attempt.

Adding or removing a trigger logs `trigger_changed` with `fleet_id`, `kind` and `by`. Only the request span covers that change, and it has no dedicated metric.

For a slow model reply, compare `model_turn_started` and `model_turn_first_text`. Look for `model_turn_completed` or `model_turn_failed` to see how the call ended. The observer in `af_providers/src/turn/observer/` logs no content.

Follow a durable task through `dt_transition` events. Check `dt_decision_recorded` and `dt_decision_funding_refused` for decision calls. If you see `dt_effect_uncertain`, check whether the external write succeeded before retrying.

For a slow browser response, check `Server-Timing: auth;dur=…, upstream;dur=…` on the steer request. Compare the browser marks `af:send`, `af:accepted`, `af:first-frame` and `af:complete`.

### Cost families

The runner's final report includes usage the daemon has yet to acknowledge. After the billing transaction commits, `afd_fleet/src/run/report/observations/mod.rs` records four samples through `af_observability`'s `producers::cost::invocation`. An export failure cannot block a charge.

- `gen_ai.invoke_agent.duration` measures elapsed runner time in seconds.
- `agentsfleet.invoke_agent.token.usage` records input and output tokens separately using `gen_ai.token.type`.
- `agentsfleet.invoke_agent.cache_read.token.usage` counts input tokens read from the cache. Adding this number to the input total would count those tokens twice.

Both token metrics use the `agentsfleet.` prefix because they summarize a whole run. The duration metric uses the standard name.

### The runner's own telemetry

If runner measurements disappear, check the host log for `telemetry_export_started` or `telemetry_export_disabled`. When `OTEL_EXPORTER_OTLP_ENDPOINT` names a collector, `afr_telemetry` starts one exporter through `af_otlp`.

The runner rejects header settings and credentials in the endpoint URL. The log names the setting and keeps the endpoint private.

Runner metrics cover provider calls and retries, sandbox startup and release, tool calls and decision evaluations. They also cover remote `MCP` connect and call latency (`agentsfleet.mcp.connect_ms` and `agentsfleet.mcp.call_ms`). They count dropped live activity and failed memory updates, and omit tenant, fleet, run and event identifiers.

To investigate a collector outage, check `agentsfleet_runner_otlp_entries_discarded_total{signal,reason}` for lost measurements.

When a tool follows a `GET` redirect, `af_egress` logs `http_redirect_started`, then `http_redirect_completed` or `http_redirect_failed`. The records include hop count, status and elapsed time. They omit destination paths, queries and bodies.

### The daemon's export path

At startup, `agentsfleetd` reads four standard OpenTelemetry environment variables.

| Knob | Default | Refused |
|---|---|---|
| `OTEL_EXPORTER_OTLP_ENDPOINT` | unset: no export, logs `startup_otel_disabled` | an endpoint `af_otlp`'s configuration refuses |
| `OTEL_EXPORTER_OTLP_HEADERS` | none | a pair with no `=` |
| `OTEL_EXPORTER_OTLP_PROTOCOL` | `http/protobuf`; `http/json` accepted | any other, `grpc` included |
| `OTEL_EXPORTER_OTLP_TIMEOUT` | 10,000 ms | zero or unreadable |

When an endpoint is set, `agentsfleetd` uses `opentelemetry-otlp` to send HTTP requests to `{endpoint}/v1/{traces,metrics,logs}`. Each exporter tries once. A failed batch increments `agentsfleet_otlp_entries_discarded_total{signal}` without blocking user requests.

The log exporter counts failures silently. A warning would send yet another record to the failing exporter.

Grafana Cloud bills samples per minute, so `af_otlp` collects cumulative metrics every 60 seconds (`COLLECT_INTERVAL`). Each restart begins a new interval under a new service instance. The daemon flushes all providers before exiting.

`logs.rs` starts logging to standard error before reading any settings. It also forwards the same `tracing` events to OTLP when enabled. Standard error keeps the logfmt format even if export fails.

See [the logging standard](../../.orly/standards/domains/logging.md) for field rules. The collector requires a credential because the Fly private network spans the whole organization.

Logs, metrics and traces share `service.name`, `service.namespace=agentsfleet` and `service.version`. They include `service.instance.id` when the daemon has a trusted identifier.

## Limits

- Dashboards show observed rates. The service has no target, error budget or alert for consuming that budget.
- Metrics omit `deployment.environment`, so a query cannot separate development from production by that label.
- The only resource measurement is `agentsfleet_process_resident_memory_bytes`. No metric family covers host, collector or datastore health, and the collector has no `hostmetrics` receiver.
- The daemon counts an HTTP 2xx response as successful delivery. It cannot detect later losses from the collector's in-memory queue.
- Look on the host for runner logs. The runner collector carries only traces and metrics because log forwarding still needs an allowlist.
- Only the daemon exports runner stream metrics. Check `agentsfleet_runner_stream_connect_total` for connection attempts and `agentsfleet_runner_stream_fallback_total` for switches to HTTP/2.
- The daemon sets no per-route limits on spans. More runners create more spans, and the batch queue drops excess spans without counting them.

## Related pages

- [Product analytics](./product_analytics.md): every PostHog event
- [Runner protocol](./runner_protocol.md): the stream that carries runner facts
- [Configuration reference](./config_reference.md): `[telemetry]` keys
- [Billing](./billing.md): exact cost in Postgres
- `playbooks/operations/observability/`: dashboards, alerts and their checks
