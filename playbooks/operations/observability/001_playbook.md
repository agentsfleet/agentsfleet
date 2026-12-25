---
type: how-to
audience: operator
verified: 2026-12-20
executable: false
---

# Set up Grafana observability

## What this does

Installs one environment folder, six dashboards and seven Grafana-managed alerts from `assets/`.
The six `dashboard*.json` files and `alerts.json` are the source for apply, review and drift checks.

Reconcile any change made in the Grafana editor back into those asset files.
Each run targets `ENV=dev` or `ENV=prod`; the gate refuses `all`.

Both environments share one Grafana stack, namespace, datasource and ingest credential.
No series carries `deployment.environment`, so a production apply adds a second dashboard over the same mixed series.
Never claim development and production isolation; see [observability limits](../../../docs/architecture/observability.md#limits).

## Before you begin

The operator completes these per environment.

1. Set `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_EXPORTER_OTLP_HEADERS` for `agentsfleetd`.
   The daemon pushes metrics through its Fly collector; nothing scrapes it.
2. Create a Grafana service account that reads the datasource and manages folders, dashboards and alert rules.
3. Enable Grafana's alert-rule resource API; Grafana 12.4 may need the `kubernetesAlertingRules` feature toggle.
4. Confirm a notification policy routes alerts labelled `service=agentsfleetd`.
5. Store these fields in item `agentsfleet-fleets-investigation-service-token`, in the vault `VAULT_DEV` or `VAULT_PROD` names:
   `grafana-url` (HTTPS), `grafana-sa-token`, `grafana-namespace`, `prometheus-datasource-uid`, `loki-datasource-uid`.
   The namespace is `default` for self-hosted organization 1.
   Grafana Cloud uses `stacks-<stack-id>`; copy it from the stack's Swagger page.
6. Tell the agent: `Grafana access and alert routing are ready for <environment>.`

## Steps

Run each command for `dev`, then repeat with `prod`.

1. 🦉 The agent checks assets, credentials and live data without writing.

   ```bash
   ALLOW_VAULT_READS=1 ACTION=check ENV=dev ./playbooks/operations/observability/00_gate.sh
   ```

   ```text
   PASS: Grafana assets are valid and reference source-owned metrics
   PASS: development Grafana credentials are present
   PASS: development Prometheus datasource scrapes agentsfleetd
   PASS: development Loki datasource returns agentsfleetd logs
   PASS: observability check completed for dev
   ```

2. The operator authorizes the Grafana changes.
3. 🦉 The agent applies them.

   ```bash
   ALLOW_VAULT_READS=1 ALLOW_OBSERVABILITY_WRITES=1 \
     ACTION=apply ENV=dev ./playbooks/operations/observability/00_gate.sh
   ```

   ```text
   PASS: development Grafana alerts are current
   PASS: observability apply completed for dev
   ```

4. 🦉 The agent runs the read-only drift check.

   ```bash
   ALLOW_VAULT_READS=1 ACTION=verify ENV=dev ./playbooks/operations/observability/00_gate.sh
   ```

   ```text
   PASS: development Grafana resources match the repository
   PASS: observability verify completed for dev
   ```

## Verify it works

- The folder holds Overview, Chat latency, API & Database, Scheduler, Models and Sandbox, and their links work.
- Queries use the pinned Prometheus datasource.
  Chat latency also takes a Tempo datasource and fleet identifier, which do not filter the other pages.
- The seven alert rules match `alerts.json`; `runner-silent` uses the freshest last-seen epoch per runner.
- The Overview page starts with the panels that show trouble.
  They are run success, chat response, where a chat's time goes, memory saves, tasks stopped without a result and runner check-ins.
- `agentsfleet_worker_running` returns at least one series.
- No token appears in process arguments or logs.

A missing series is not zero, and a zero does not prove the export path healthy.
A family with no activity has no series; check a real run first.
An unmapped provider omits `gen_ai.provider.name`, not the whole span.
Check collector logs for downstream and metrics-ingest refusals, plus SDK export-loss counters.

## Collector metric conversion

- The daemon accumulates cumulative totals in process; the Fly collector forwards them unchanged.
- The Fly collector keeps `memory_limiter`, `delta_to_cumulative`, then `batch` for older producers.
- The runner's host collector (`deploy/baremetal/otelcol-runner.yml`) still converts the runner's delta histograms.
- `delta_to_cumulative` keeps at most 10,000 streams in memory and drops a stream idle for five minutes.
  A restart or expired stream starts a new cumulative window.
- The exporter queue is also in memory.

## Round-trip percentiles (p95 and p99, per fleet)

`agentsfleetd` records one `fleet.delivery` span per settled report on the daemon's clock, running from turn creation to the `turn_complete` publish. `gen_ai.agent.id` identifies the fleet, and each segment is a millisecond attribute:

| Attribute | Measured by | From → to |
|---|---|---|
| `agentsfleet.delivery.queue_wait_ms` | daemon | event created → run issued |
| `agentsfleet.delivery.memory_ms` | runner | memory read, only for a run without a memory window |
| `agentsfleet.delivery.model_ms` | runner | the model's turns |
| `agentsfleet.delivery.tools_ms` | runner | the tools those turns called |
| `agentsfleet.delivery.sandbox_wait_ms` | runner | sandbox calls delayed by preparation |
| `agentsfleet.delivery.settle_ms` | runner | hold-or-destroy → start of the report post |
| `agentsfleet.delivery.complete_ms` | daemon | report received → `turn_complete` published |

Segments overlap (sandbox wait runs beside model time), so never sum their percentiles. A missing attribute has no sample and is not zero.

Whole round trip per fleet, with Tempo's metrics generator and local blocks:

```traceql
{ name = "fleet.delivery" && span."gen_ai.agent.id" = "$fleet_id" } | quantile_over_time(duration, .95, .99)
```

Without the generator, run plain search and set the panel transformation to **Reduce → Calculations: 95th %, 99th %** over `Duration`:

```traceql
{ name = "fleet.delivery" && span."gen_ai.agent.id" = "$fleet_id" }
```

One segment per fleet (swap in any attribute from the table above):

```traceql
{ name = "fleet.delivery" && span."gen_ai.agent.id" = "$fleet_id" } | quantile_over_time(span."agentsfleet.delivery.model_ms", .95, .99)
```

Every span left by one chat across daemon and runner, by turn identifier:

```traceql
{ span."agentsfleet.turn.id" = "$turn_id" }
```

Fallback `fleet.load` or `fleet.capture` spans carry no turn identifier; filter by fleet within the assignment-to-report window:

```traceql
{ name =~ "fleet.load|fleet.capture" && span."gen_ai.agent.id" = "$fleet_id" }
```

One daemon stage per fleet (`agentsfleet.<verb>.<stage>_ms`):

```traceql
{ name = "fleet.report" && span."gen_ai.agent.id" = "$fleet_id" } | quantile_over_time(span."agentsfleet.report.commit_ms", .95, .99)
```

Fleet-wide per stage against Prometheus (no fleet identity; `stage` is `event_to_assign`, `assign_to_first_chunk`, `event_to_first_chunk`, `run_to_first_chunk`, `assign_to_report`, `report_to_complete`, `event_to_complete`, `model`, or `tools`). `lane` is `chat`, `task` or `subagent`; keep it in the query, because one durable task's minutes can set the p99 for every chat:

```promql
histogram_quantile(0.95, sum by (le, stage) (rate(agentsfleet_fleet_delivery_stage_seconds_bucket{lane="chat"}[5m])))
histogram_quantile(0.99, sum by (le, stage) (rate(agentsfleet_fleet_delivery_stage_seconds_bucket{lane="chat"}[5m])))
```

`duration` is in nanoseconds and each `agentsfleet.delivery.*_ms` attribute is in milliseconds. Each Tempo panel reads at most 1,000 matching spans in the selected range; narrow the time window when a search reaches that limit. To verify, send ten chats to one fleet and run the first query in Grafana Explore against Tempo. If empty, check the daemon's OpenTelemetry Protocol (OTLP) export settings in [Before you begin](#before-you-begin) and confirm a report settled.
