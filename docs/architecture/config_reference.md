---
type: reference
audience: operator
verified: 2026-12-07
product_version: 0.99.0
executable: false
---

# Configuration reference: `agentsfleetd` and `agentsfleet-runner`

> Read this when you change a daemon or runner configuration key, or when a deployment is slow or refuses work under load. Parent: [`README.md`](./README.md).

## What it is

Each binary reads one TOML file, and every key in it is optional.

| Binary | File named by | Parser |
|---|---|---|
| `agentsfleetd` | `--config FILE` or `AGENTSFLEET_CONFIG_FILE` | `rustd/crates/daemon/main/src/config/` (`settings/`, `tuning/`, `mod.rs`) |
| `agentsfleet-runner` | `AGENTSFLEET_RUNNER_CONFIG_FILE` | `rustd/crates/runner/main/src/config/` (`mod.rs`, `tuning/`, `firecracker.rs`) |

Each default below is the value in code today.
The Fly files in `deploy/fly/` and `deploy/baremetal/agentsfleet-runner.toml` carry the tuning keys with comments.

A minimal daemon file that raises the request ceiling and names a smaller pool:

```toml
[server]
max_in_flight_requests = 512

[database]
max_connections = 10
```

A file with an unknown key, such as a retired `[fleets]` section, stops boot before any socket opens:

```text
agentsfleetd cannot boot: 1 environment fault
  AGENTSFLEET_CONFIG_FILE is set but unusable <varies>
```

## Why it exists

Every limit in code is a constant first, so a deployment with no file runs on tested defaults.
The file exists for the numbers an operator must move for one deployment: pool sizes, ceilings and timeouts.
Boot refuses a bad value instead of guessing, so a typo never ships silently.

## How it behaves

### Tuning for performance

Start here when a deployment is slow or refusing work under load.
Each row reads as: what you see, the key, which way to move it, and what the move costs.

| You see | Key | Move | Cost |
|---|---|---|---|
| Callers get `429` with `UZ-API-001` and `Retry-After: 1`, while CPU and the pool have room | `[server] max_in_flight_requests` (256) | Raise | More requests compete for CPU and database connections at once |
| Requests get slower as load rises, but few are refused | `[server] max_in_flight_requests` | Lower | More callers get `429` and retry |
| Dashboards get `503` with `UZ-API-002` when opening live streams | `[server] max_sse_streams` (256) | Raise | Each open stream holds memory for minutes |
| Requests wait for a database connection; Postgres has free slots | `[database] max_connections` (20), or `[database.api] max_connections` | Raise | Uses Postgres slots; keep the sum across replicas under Postgres `max_connections` |
| The first requests after a quiet spell are slow | `[database] min_connections` (unset: a quarter of the pool, 5 of 20) | Raise | Idle connections sit open on Postgres |
| Short load spikes fail with `UZ-INTERNAL-001` | `[database] acquire_timeout_seconds` (5) | Raise | Callers wait longer before they see a failure |
| Turns wait while runners sit idle | `[runners] turns_per_assignment_pass` (64) | Raise | Each assignment pass reads more rows |
| After a NATS wake link restart or a garbled wake-up, waiting work reaches runners slowly | `[runner.scheduling] max_concurrent_recovery_assignments` (8) | Raise | That catch-up puts more load on the database at once |
| `agentsfleet_fleet_ready_wake_queue_events_total` shows `evicted` wake-ups | `[nats] wake_queue_capacity_fleets` (unset: `default_wake_queue_size`, 64) | Raise | More memory per daemon; evicted work is not lost, it stays in Postgres |
| New messages are refused during a burst that runners can absorb | `[turns] max_queued_turns` (100,000) | Raise | A larger backlog waits longer for a runner |
| Clients page through long lists one small page at a time | `[api] default_page_size` (50) | Raise | Each list read returns more rows |
| One large list read slows the API or the database | `[api] max_page_size` (100) | Lower | Clients need more requests for a full list |
| Runner metrics show the runner label `_other` | `[telemetry] max_metric_series` (4,096) | Raise | The metrics backend stores more series |
| Runs die out of memory | Runner `[sandbox] memory_mib` (2,048) | Raise | Fewer runs fit on one host |
| Runs fail with a full disk | Runner `[sandbox] disk_mib` (4,096) | Raise | Fewer runs fit on the host's disk |
| Builds and installs inside runs are slow on disk | Runner `[sandbox] io_mib_per_second` (200) | Raise | One busy run can slow the other runs on the host |
| Long model replies fail mid-stream after a silence | Runner `[inference] stream_idle_timeout_seconds` (300) | Raise | A stuck provider holds the run longer |
| Decision calls time out on a slow model | Runner `[provider] decision_call_timeout_seconds` (12) | Raise | A stuck call holds the run longer |

A runner's worker count has no file key; the daemon sends it over the runner link (`afr_supervisor/src/worker_pool/mod.rs`).

### `agentsfleetd` keys

Sizes use mebibytes (MiB) and kibibytes (KiB). A count, size or timeout refuses `0` unless the table says otherwise.

#### `[server]`

| Key | Default | Change it when… |
|---|---|---|
| `port` | `PORT` | You serve on another port; `serve --port` wins over it |
| `api_url` | `API_URL` | The public API address changes |
| `app_url` | `APP_URL` | The public app address changes |
| `max_in_flight_requests` | 256 | Callers get `429 UZ-API-001` while the machine has room; lower it when latency climbs |
| `max_sse_streams` | 256 | Dashboards get `503 UZ-API-002`; lower it when streams use too much memory |
| `drain_timeout_seconds` | 15 | Shutdown cuts off requests that were close to done |
| `background_task_join_timeout_seconds` | 10 | Shutdown logs background tasks that did not stop in time |
| `max_live_activity_notices` | 16 | Live activity on dashboards lags behind runs |
| `max_request_body_mib` | 1 | Senders get `413` for bodies they need to send, such as webhook deliveries, or large bodies use too much memory (lower it); a route that carries chat text or a runner frame reads the larger size it needs |
| `read_timeout_seconds` | 300 | Clients on slow links are dropped while still sending a request, or stalled connections hold sockets too long (lower it); it bounds a request's headers and then its body, never a response, and an idle HTTP/1 keep-alive connection closes after the same time |
| `max_request_header_bytes` | 16,384 | Large request heads fail with `431` (raise), or you want tighter header caps (lower); at least 8,192 |
| `shed_retry_after_seconds` | 1 | Load-shed `429` responses should ask callers to wait longer before retrying |
| `readyz_probe_timeout_seconds` | 2 | `/readyz` fails transiently under brief Postgres or bus latency |
| `sse_keep_alive_seconds` | 15 | Idle Server-Sent Events (SSE) dashboard streams drop through strict proxies (lower), or heartbeats add unnecessary traffic (raise) |
| `sse_resubscribe_min_backoff_ms` | 250 | SSE bus resubscribes should start faster or slower after a disconnect |
| `sse_resubscribe_max_backoff_seconds` | 5 | SSE bus resubscribe backoff ceiling after repeated bus errors |

#### `[api]`

| Key | Default | Change it when… |
|---|---|---|
| `default_page_size` | 50 | Clients that name no size need more or fewer rows |
| `max_page_size` | 100 | Large list reads slow the database, or clients need bigger pages |
| `default_thread_page_size` | 25 | The chat view loads too few or too many messages at first |
| `max_thread_page_size` | 100 | Large chat reads slow the database |

#### `[database]`

These are defaults for both roles. The environment and the role sections can win over them; see Precedence.

| Key | Default | Change it when… |
|---|---|---|
| `max_connections` | 20 | Requests wait for connections and Postgres has free slots |
| `min_connections` | unset: a quarter of `max_connections` | The first requests after idle are slow |
| `acquire_timeout_seconds` | 5 | Load spikes fail with `UZ-INTERNAL-001` |
| `connect_timeout_seconds` | 10 | Startup fails to reach a slow or distant Postgres |
| `idle_timeout_minutes` | 10 | Idle connections crowd Postgres, or reconnects are frequent |
| `max_connection_lifetime_minutes` | 30 | A Postgres failover takes too long to be picked up |

#### `[database.api]` and `[database.migrator]`

Each key overrides `[database]` and the environment for that role only.

| Key | Default | Change it when… |
|---|---|---|
| `max_connections` | from `[database]` | One role needs its own pool size |
| `min_connections` | from `[database]` | One role needs its own warm floor; the migrator ships with 0 |
| `acquire_timeout_ms` | from `[database]` | One role should wait longer or shorter for a connection |
| `connect_timeout_ms` | from `[database]` | One role reaches Postgres over a slower path |
| `idle_timeout_seconds` | from `[database]` | One role holds idle connections too long |
| `max_lifetime_seconds` | from `[database]` | One role should pick up a failover sooner |
| `ping_after_idle_ms` | 1,000 | Connections that sat idle fail on first use |

#### `[database.migration]`

| Key | Default | Change it when… |
|---|---|---|
| `lock_max_attempts` | 30 | Deploys fail because another replica holds the migration lock |
| `lock_retry_interval_ms` | 1,000 | You want lock polls closer together or further apart |

#### `[runner.listener]`

| Key | Default | Change it when… |
|---|---|---|
| `address` | `[::]:4443` | Runners must reach the daemon on another address or port |
| `tls_cert_file` | required | The certificate chain moves |
| `tls_key_file` | required | The private key moves |
| `max_udp_payload_bytes` | 1,232 | The network path carries larger packets than a 1,280-byte IPv6 path |
| `max_connections` | 512 | One daemon replica serves more concurrent runner connections (raise) or caps listener fan-out (lower) |
| `quic_listen_backlog` | 128 | Runner reconnect storms outpace the pending QUIC handshake backlog |

#### `[runner.stream.control]` and `[runner.stream.data]`

| Key | Default | Change it when… |
|---|---|---|
| `control.max_buffered_bytes` | 16 MiB | Heartbeats and renewals queue behind each other under many runners |
| `data.max_buffered_bytes` | 64 MiB | Work offers and reports queue under many busy runners |

#### `[runner.run]`, `[runner.health]`, `[runner.sandboxes]`

| Key | Default | Change it when… |
|---|---|---|
| `run.ttl_seconds` | 38 | A run's lease lapses on a slow link; shorter finds a dead runner sooner |
| `run.funds_check_ticks` | 3 | Renewal ticks between wallet funds checks on plain chat runs; must satisfy `funds_check_ticks × heartbeat_interval_seconds < ttl_seconds` |
| `health.heartbeat_interval_seconds` | 10 | Runners should report more or less often |
| `health.offline_after_seconds` | unset: 3 × `ttl_seconds` (114) | Runners are marked offline too fast or too slow |
| `health.healthy_before_uncordon_seconds` | 30 | A recovered runner should get work sooner or later |
| `sandboxes.max_idle_park_seconds` | 600 | Frozen sandboxes hold host resources too long, or follow-ups miss a warm sandbox |

#### `[runner.recovery]` and `[runner.scheduling]`

| Key | Default | Change it when… |
|---|---|---|
| `recovery.resume_from_checkpoint` | `false` | You want a lost run to resume from its checkpoint |
| `scheduling.max_concurrent_recovery_assignments` | 8 | Catch-up after a wake link restart is slow, or loads the database |
| `scheduling.recovery_extra_pages_per_host` | 4 | Extra deferred assignment pages scanned per host during recovery drain |

#### `[runners]`

| Key | Default | Change it when… |
|---|---|---|
| `max_message_mib` | 32 | You want runners to frame smaller messages; it cannot go above 32, and bounds chat/history/checkpoint frames and routes |
| `max_control_message_mib` | 2 | You want runners to frame smaller control messages; it cannot go above 2 |
| `turns_per_assignment_pass` | 64 | Turns wait while runners sit idle, or each pass reads slowly |
| `subscription_repair_min_backoff_ms` | 100 | Initial wait between two bus subscription repairs |
| `max_subscription_repair_backoff_seconds` | 5 | Bus subscriptions take too long to come back after a NATS hiccup |
| `command_resubscribe_min_backoff_ms` | 100 | Initial wait re-opening a runner's NATS command subscription |
| `command_resubscribe_max_backoff_seconds` | 5 | Longest wait re-opening a runner's NATS command subscription |
| `fallback_renewals_in_flight` | 8 | Maximum concurrent per-run fallback renewals during a renewal batch |

The daemon sends `max_message_mib` and `max_control_message_mib` to each runner when it connects.

#### `[nats]`

| Key | Default | Change it when… |
|---|---|---|
| `dev_namespace` | `AGENTSFLEET_DEV_NAMESPACE` | Several developers share one NATS cluster |
| `wake_queue_capacity_fleets` | `AGENTSFLEET_RUNNER_WAKE_QUEUE_CAPACITY`, then `default_wake_queue_size` | Wake-ups are evicted under load |
| `default_wake_queue_size` | 64 | You want another queue size when neither of the above names one |
| `max_wake_queue_size` | 65,536 | You need a wake queue larger than 65,536 |
| `channel_capacity` | 256 | Local NATS broadcast channels lag under high wake or activity fan-out (1 to 65,536) |
| `subscription_capacity` | 4,096 | Native NATS client subscription buffer overflows during bursts (1 to 1,048,576) |
| `connect_timeout_ms` | 5,000 | NATS seed connection at boot times out (100 to 60,000) |
| `publish_deadline_ms` | 250 | NATS publish and flush calls time out on a slower link (10 to 10,000) |
| `debt_window_ms` | 2,000 | Pre-disconnect window owed a reconnect gap marker (100 to 60,000) |
| `debt_subjects_max` | 4,096 | Distinct subjects tracked in disconnect debt before global gap fallback (1 to 65,536) |

#### `[turns]` and `[turns.checkpoints]`

| Key | Default | Change it when… |
|---|---|---|
| `max_runs_per_turn` | 3 | Turns fail after runner crashes that a further try would survive |
| `max_queued_turns` | 100,000 | New messages are refused in a burst, or a backlog waits too long |
| `backlog_sample_every_turns` | unset: `min(1,000, max_queued_turns)` | You want backlog recount cadence tighter or looser per admitted turn |
| `backlog_sample_interval_seconds` | 5 | Backlog count cache staleness while admitting turns |
| `backlog_refusing_sample_interval_ms` | 500 | Backlog count cache staleness while refusing at ceiling |
| `history_turns_per_page` | 100 | Loading chat history for a run is slow |
| `checkpoints.retention_days` | 7 | Settled turns' checkpoints should be kept longer or shorter |
| `checkpoints.transfer_window_minutes` | 15 | Large checkpoint uploads or restores run out of time |
| `checkpoints.restore_pin_minutes` | 2 | A restore loses its checkpoint to deletion mid-way |
| `checkpoints.orphan_after_minutes` | 60 | Uploads that never finished hold storage too long |
| `checkpoints.keep_generations` | 2 | Ready turn-checkpoint generations kept per turn; at least 2 so the live head remains pinned while a replacement commits |
| `checkpoints.link_ttl_minutes` | 5 | Presigned upload and download URL lifetime ceiling for turn checkpoints |
| `checkpoints.maintenance_page_size` | 100 | Turn-checkpoint owner rows scanned per maintenance pass |

#### `[context]`

| Key | Default | Change it when… |
|---|---|---|
| `small_model_max_tokens` | 200,000 | Models are put in the wrong tool-window class |
| `large_model_min_tokens` | 1,000,000 | Models are put in the wrong tool-window class |
| `small_tool_window_count` | 10 | Small models run out of context, or forget recent tool calls |
| `default_tool_window_count` | 20 | Mid-size models run out of context, or forget recent tool calls |
| `large_tool_window_count` | 30 | Large models could keep more tool history |
| `memory_checkpoint_every` | 5 | Turns between automatic memory checkpoints |
| `stage_chunk_threshold_percent` | 90 | Context fill percentage at which a stage compacts (1 to 90) |

#### `[billing]`

| Key | Default | Change it when… |
|---|---|---|
| `price_book_cache_count` | 1,024 | You meter more models than the cache holds |
| `run_nanos_per_sec` | 100,000 | Per-second compute runtime billing rate, in nanodollars (`0` disables runtime metering) |
| `estimate_floor_input_tokens` | 100 | Pre-run wallet admission floor input token count |
| `estimate_floor_output_tokens` | 100 | Pre-run wallet admission floor output token count |
| `starter_credit_nanodollars` | 5,000,000,000 | One-time starter credit granted to new tenants at signup, in nanodollars (`0` disables starter credit) |

#### `[durable_tasks]`, `[durable_tasks.checkpoints]`, `[durable_tasks.decisions]`, `[durable_tasks.effects]`

| Key | Default | Change it when… |
|---|---|---|
| `slice_seconds` | 600 | Tasks should check their funds more or less often |
| `operation_timeout_seconds` | 30 | GitHub reads or storage calls inside a task time out |
| `terminal_retention_days` | 7 | Finished tasks' checkpoints should be kept longer or shorter |
| `read_timeout_seconds` | 5 | Combined pool-acquire and query deadline for durable-task reads |
| `checkpoints.keep_generations` | 3 | A task should keep more or fewer past saves |
| `checkpoints.upload_link_ttl_minutes` | 5 | Runners' upload links expire before large uploads start |
| `checkpoints.download_link_ttl_minutes` | 5 | Runners' download links expire before large downloads start |
| `checkpoints.transfer_window_minutes` | 15 | Large task checkpoints run out of time |
| `checkpoints.restore_pin_minutes` | 30 | A restore loses its checkpoint to deletion mid-way |
| `checkpoints.orphan_after_minutes` | 60 | Uploads that never finished hold storage too long |
| `checkpoints.objects_per_delete_call` | 256 | One maintenance pass should collect more or fewer objects |
| `checkpoints.restore_page_size` | 100 | Restore checkpoint object authorization page size |
| `checkpoints.max_history_bytes` | 67,108,864 | Maximum plaintext conversation history bytes across checkpoints |
| `decisions.reserve_nanodollars` | 20,000,000 | Funding reserve held per decision call, in nanodollars (`0` disables reserve) |
| `decisions.logical_expiry_seconds` | 30 | Logical expiry window for a decision call reservation |
| `effects.preparation_timeout_seconds` | 90 | Publication preparation intent deadline window |

#### `[fleet.durable_tasks]` and `[fleet.durable_tasks.defaults]`

Unset, each `[fleet.durable_tasks]` limit allows any amount. The defaults apply to new objectives only.

| Key | Default | Change it when… |
|---|---|---|
| `max_unfinished_per_fleet` | no limit | One fleet opens too many objectives at once |
| `max_inputs_per_safe_boundary` | no limit | One read recovers too many inputs |
| `max_actions_per_message` | no limit | One message carries too many actions |
| `max_objective_bytes` | no limit | Objectives are too large to store |
| `max_title_bytes` | no limit | Titles are too long for the interface |
| `max_completion_questions` | no limit | Objectives carry too many completion questions |
| `max_question_text_bytes` | no limit | Completion questions are too long |
| `max_authored_question_bytes` | no limit | A question and its criteria together are too long |
| `defaults.model_budget_nanodollars` | 5,000,000,000 | New objectives need a larger or smaller model allowance |
| `defaults.wall_seconds` | 604,800 | New objectives should live longer or shorter |
| `defaults.running_seconds` | 7,200 | New objectives need more or less active time |
| `defaults.max_runs` | 12 | New objectives need more or fewer runs |
| `defaults.max_publication_attempts` | 8 | New objectives need more or fewer publication tries |
| `defaults.max_decision_calls` | 128 | New objectives need more or fewer decision calls |

#### `[fleet.create]`

| Key | Default | Change it when… |
|---|---|---|
| `replay_window_hours` | 24 | A repeated fleet create should replay its first answer for longer or shorter |

Its settings reach `afd_fleet_lifecycle`, the crate that creates a fleet, as `FleetTuning`.
Within the window, a create that repeats its `operation_id` answers the first fleet ([API resources](./api_resources.md#shared-wire-rules)).

#### `[auth]`

| Key | Default | Change it when… |
|---|---|---|
| `cli_login_ttl_seconds` | 300 | People need more time to approve a CLI login |
| `cli_login_code_replay_seconds` | 60 | A login code should be refused for reuse for longer |
| `max_cli_login_code_attempts` | 5 | People mistype codes often; it cannot go above 10 |
| `oauth_state_ttl_minutes` | 10 | Connector sign-in links expire before people finish |
| `identity_timeout_seconds` | 5 | Calls to the identity provider time out |
| `jwks_fetch_timeout_seconds` | 5 | Fetching signing keys times out |
| `jwks_cache_hours` | 6 | The identity provider rotates keys more often |
| `jwks_stale_grace_minutes` | 15 | Sign-in fails during a short identity provider outage |
| `jwks_min_refresh_seconds` | 30 | Unknown keys cause too many refetches |
| `capability_cache_ttl_seconds` | 60 | Fetched OpenID Connect (OIDC) user capability claims should expire sooner or later |
| `capability_stale_grace_minutes` | 15 | Stale user capability claims should be served longer or shorter during outages |
| `capability_cache_count` | 4,096 | Distinct subjects held in the user capability cache |
| `invite_ttl_days` | 7 | Pending team invitation lifetime, in days (1 to 365) |

#### `[credentials]`

| Key | Default | Change it when… |
|---|---|---|
| `token_cache_count` | 8,192 | You hold more live tokens than the cache keeps |
| `platform_key_cache_minutes` | 5 | A rotated platform model key should reach runs sooner |
| `platform_key_cache_count` | 1,024 | Platform model keys kept in memory |
| `assumed_token_ttl_minutes` | 5 | A provider's tokens without an expiry live longer or shorter |
| `exchange_timeout_seconds` | 10 | Vendor token exchanges time out over a slow upstream |
| `token_expiry_skew_seconds` | 60 | Pre-expiry refresh safety margin for cached upstream connector tokens |

#### `[connectors]`

| Key | Default | Change it when… |
|---|---|---|
| `slack_api_url` | `SLACK_API_URL` | Tests point Slack calls at a stub |
| `github.installation_token_ttl_minutes` | 60 | You want GitHub tokens renewed sooner; it cannot go above 60 |
| `github.api_timeout_seconds` | 10 | Durable-task GitHub REST calls time out |
| `github.rate_limit_fallback_cooldown_seconds` | 300 | Fallback cooldown on rate-limited GitHub responses without reset headers |
| `github.max_response_bytes` | 2,097,152 | Maximum GitHub REST response body bytes streamed into memory |
| `slack.post_timeout_seconds` | 5 | Posting answers to Slack times out |
| `slack.answer_check_timeout_seconds` | 3 | Checking for an earlier answer times out |
| `slack.thread_read_timeout_ms` | 1,500 | Reading Slack threads times out |
| `slack.clock_skew_seconds` | 300 | Lookback window scanning Slack thread replies for already-posted answers |
| `mail.send_timeout_seconds` | 10 | Invite emails time out |
| `qstash.attempt_timeout_ms` | 2,500 | Calls to QStash, the schedule service, time out |
| `qstash.call_budget_seconds` | 10 | All QStash tries together need more or less time |
| `qstash.max_attempts` | 3 | QStash calls fail on short outages |
| `qstash.initial_backoff_ms` | 200 | Initial pause between QStash tries |
| `qstash.max_retry_delay_ms` | 800 | QStash tries should wait longer between each other |
| `qstash.sync_fence_seconds` | 30 | Schedule sync fence lease duration |
| `webhooks.max_drift_seconds` | 300 | Inbound signed webhook timestamp replay tolerance |

#### `[outbound]`, `[outbound.retries]`, `[outbound.claims]`

| Key | Default | Change it when… |
|---|---|---|
| `max_in_flight_deliveries` | 8 | Maximum vendor calls in flight across all destination lanes |
| `lane_depth` | 32 | Maximum queued outbound deliveries per destination lane |
| `retries.max_attempts` | 3 | Answers to Slack and other vendors fail on short outages |
| `retries.initial_backoff_ms` | 200 | The first retry comes too soon or too late |
| `retries.max_backoff_ms` | 800 | Retries wait too long; each wait delays the answers behind it |
| `claims.ttl_seconds` | 30 | Delivery claim lease lifetime without renewal (at least 3) |
| `claims.renew_interval_seconds` | 10 | Delivery claim renewal cadence; at most one third of `claims.ttl_seconds` |

#### `[identity]`

| Key | Default | Change it when… |
|---|---|---|
| `issuer` | `OIDC_ISSUER` | The identity provider changes |
| `audience` | `OIDC_AUDIENCE` | The API's public address changes |
| `jwks_url` | `OIDC_JWKS_URL` | Signing keys move |
| `clerk_api_base` | `CLERK_API_BASE` | The Clerk API address changes |
| `platform_admin_workspace_id` | `PLATFORM_ADMIN_WORKSPACE_ID` | The platform admin workspace changes |

#### `[telemetry]` and `[telemetry.otlp]`

OpenTelemetry Protocol (OTLP) is the export format for traces, logs and metrics.

| Key | Default | Change it when… |
|---|---|---|
| `log_level` | `AGENTSFLEET_LOG_LEVEL` | You need more or less log detail |
| `posthog_host` | `POSTHOG_HOST` | Product analytics go to another host |
| `otlp_endpoint` | `OTEL_EXPORTER_OTLP_ENDPOINT` | The collector moves |
| `otlp_protocol` | `OTEL_EXPORTER_OTLP_PROTOCOL` | The collector speaks another protocol |
| `max_metric_series` | 4,096 | Runner metrics show runner `_other` |
| `metric_max_age_seconds` | 120 | Model catalogue metrics drop out because their snapshot is older than this |
| `max_sampled_models` | 256 | Model catalogue rows sampled into metrics gauges per export tick |
| `otlp.metrics_export_interval_seconds` | 60 | Dashboards need fresher metrics, or export costs too much |
| `otlp.trace_export_interval_seconds` | 5 | Traces arrive late |
| `otlp.log_export_interval_seconds` | 1 | Logs arrive late, or export too often |
| `otlp.export_timeout_seconds` | SDK default | Exports to a slow collector time out |
| `otlp.trace_queue_capacity` | 2,048 | Spans are dropped under load |
| `otlp.trace_batch_size` | 512 | The collector refuses large batches |
| `otlp.log_queue_capacity` | 2,048 | Log records are dropped under load |
| `otlp.log_batch_size` | 512 | The collector refuses large batches |
| `otlp.shutdown_flush_timeout_seconds` | 8 | Deadline for flushing buffered telemetry on process shutdown (must stay below `[server] background_task_join_timeout_seconds`) |

#### `[checkpoint]`, `[checkpoint.storage]`, `[checkpoint.maintenance]`

`cipher` names what seals a new checkpoint under its workspace's key. Each checkpoint records the cipher that sealed it, so a restore opens it after the setting changes.

| Key | Default | Change it when… |
|---|---|---|
| `cipher` | `aes_256_gcm` | You measure a save and a restore without encryption: `plain` stores bytes as they are, and boot logs `checkpoint_cipher_plain` |
| `max_tree_entries` | 400,000 | Maximum expanded tree entries verified per checkpoint manifest |

A save uploads at most the ceiling for its kind, counted in new bytes with authentication tags. The daemon refuses a save above it.

It tells the fleet's owner once per streak of refusals, since every later save is refused too while the excess stays.
The first save that fits again says so.

The numbers are Indy's (Nov 28, 2026).

| Key | Default | Change it when… |
|---|---|---|
| `turn_save_ceiling_bytes` | 17,179,869,184 | A turn's workspace grows past 16 GiB of new bytes in one save |
| `task_base_save_ceiling_bytes` | 17,179,869,184 | A task's retained base grows past 16 GiB |
| `task_increment_save_ceiling_bytes` | 1,073,741,824 | A task changes more than 1 GiB between saves |

Without `endpoint`, `bucket`, and `credential_name` under `[checkpoint.storage]`, the daemon stores no task checkpoints in R2, Cloudflare's object storage. Those three fields must be set together.

| Key | Default | Change it when… |
|---|---|---|
| `storage.endpoint` | none | You turn on checkpoint storage; an `r2.cloudflarestorage.com` account address |
| `storage.bucket` | none | You turn on checkpoint storage |
| `storage.credential_name` | none | The vault row holding the R2 credentials changes |
| `storage.signing_concurrency` | 4 | Concurrent presigned URL signing operations for task and turn checkpoints |
| `storage.request_timeout_seconds` | 60 | Per-request `object_store` R2 retry timeout |
| `storage.http_client_timeout_seconds` | 300 | End-to-end guarded HTTP client timeout for storage and GitHub calls |
| `maintenance.period_seconds` | 300 | Period between checkpoint maintenance passes and purge claim lease |
| `maintenance.purge_concurrency` | 4 | Concurrent R2 delete calls per checkpoint purge pass |

### `agentsfleet-runner` keys

#### `[inference]`, `[provider]`, `[provider_retries]`

| Key | Default | Change it when… |
|---|---|---|
| `inference.connect_timeout_seconds` | 10 | Model calls fail to connect over a slow network |
| `inference.stream_idle_timeout_seconds` | 300 | Long replies fail after a silence mid-stream |
| `provider.decision_connect_timeout_seconds` | 3 | Decision calls fail to connect |
| `provider.decision_call_timeout_seconds` | 12 | Decision calls time out on a slow model |
| `provider.decision_max_attempts` | 2 | Disable decision retries on `429`/`529` (`1` disables retry; Postgres schema caps attempts at `2`) |
| `provider.decision_retry_backoff_ms` | 250 | Fallback retry pause after a decision `429`/`529` without `Retry-After` (1 to 30,000) |
| `provider.evidence_summary_max_tokens` | 2,048 | Output token cap for semantic evidence summary calls (1 to 65,536) |
| `provider.evidence_summary_timeout_seconds` | 30 | Timeout for semantic evidence summary calls (1 to 600) |
| `provider.token_count_timeout_seconds` | 10 | Token-count calls time out |
| `provider.max_token_count_reply_kib` | 16 | Token-count replies are refused as too large |
| `provider.token_count_confirm_percent` | 80 | Local context fill percent triggering native provider token confirmation (1 to 100) |
| `provider_retries.max_attempts` | 3 | Model calls fail on short provider errors |
| `provider_retries.max_stream_open_attempts` | 3 | Streams fail to open on short provider errors |
| `provider_retries.initial_backoff_ms` | 1,000 | The first retry comes too soon or too late |
| `provider_retries.max_retry_after_seconds` | 60 | Providers ask for longer waits that you want to honor |

#### `[supervisor]`, `[daemon]`, `[daemon.stream.control]`, `[daemon.stream.data]`

| Key | Default | Change it when… |
|---|---|---|
| `supervisor.daemon_max_attempts` | 5 | Calls to the daemon fail on short outages |
| `supervisor.daemon_initial_backoff_ms` | 250 | Reconnects start too soon or too late |
| `supervisor.daemon_max_backoff_ms` | 30,000 | Reconnects wait too long after an outage |
| `supervisor.max_concurrent_file_operations` | 2 | Checkpoint captures are skipped because both slots are busy |
| `supervisor.shutdown_grace_seconds` | 35 | Soft-shutdown drain window for pending reports before forced stop (1 to 3,600) |
| `daemon.call_timeout_seconds` | 20 | Calls to a busy daemon time out |
| `daemon.max_activity_batches_held` | 4 | Live activity is dropped while the daemon is busy |
| `daemon.max_activity_batch_kib` | 64 | Live activity updates are split too finely |
| `daemon.activity_flush_interval_ms` | 250 | Partial live-tail batch flush interval (1 to 60,000) |
| `daemon.activity_drain_timeout_seconds` | 5 | Post-settlement live-tail drain deadline (1 to 300) |
| `daemon.http3_skip_seconds` | 30 | Cooldown skipping HTTP/3 after UDP failure while HTTP/2 connects |
| `daemon.max_udp_payload_bytes` | unset (1,232) | Network path carries larger QUIC packets (1,200 to 65,507) |
| `daemon.stream.control.max_buffered_bytes` | 16 MiB | Control-frame buffer across send and receive (at least 12 MiB) |
| `daemon.stream.data.max_buffered_bytes` | 64 MiB | Work, report, and progress frame buffer across send and receive (at least 64 MiB) |

#### `[sandbox]`

| Key | Default | Change it when… |
|---|---|---|
| `memory_mib` | 2,048 | Runs die out of memory, or you want more runs per host |
| `disk_mib` | 4,096 | Runs fill their disk, or you want more runs per host |
| `io_mib_per_second` | 200 | Disk-heavy runs are slow, or one run starves the others |
| `ready_timeout_seconds` | 10 | New sandboxes fail to start in time on a slow host |
| `cpu_millicores` | 2,000 | Runs are slow on CPU-bound work (raise), or you want more runs per host's processors (lower); at most 32,000, Firecracker's 32 virtual CPUs |
| `pids_max` | 512 | `sandbox_pids_limit_hit` shows runs whose forks were refused at the cap (raise), or one run's processes should be held tighter (lower); at most 4,194,304, the kernel's `PID_MAX_LIMIT` |
| `park_resume_timeout_seconds` | 2 | Parked sandboxes are given up for fresh ones on a slow host (`sandbox_resume_failed`) |
| `build_after_answer_timeout_seconds` | 20 | Fast answers abandon parallel sandbox checkouts before they can park (1 to 600) |
| `park_free_worker_reserve` | 1 | Free worker slots kept unconsumed by parked sandboxes (`0` allows single-worker hosts to park; 0 to 64) |
| `shared_memory_share` | 4 | Divisor of guest memory allocated to `/dev/shm` (`memory_mib / shared_memory_share`; 1 to 64) |

#### `[firecracker]`

Every build parses it, and only the Firecracker engine uses it (`main/src/config/firecracker.rs`).

| Key | Default | Change it when… |
|---|---|---|
| `firecracker` | `/usr/local/bin/firecracker` | The host installs the virtual machine monitor elsewhere |
| `jailer` | `/usr/local/bin/jailer` | The host installs the jailer elsewhere |
| `kernel` | `/usr/local/lib/agentsfleet/vmlinux` | The host keeps the guest kernel elsewhere |
| `initrd` | `/usr/local/lib/agentsfleet/guest.cpio` | The host keeps the guest's initial file system elsewhere |
| `mke2fs` | `/usr/sbin/mke2fs` | The host installs `mke2fs` elsewhere |
| `toolbox_keep_releases` | 2 | Newest verified toolbox releases kept mounted for rollback (1 to 32) |
| `first_jail_id` | 600,100,001 | Another range on the host owns these user and group IDs; one per running microVM and warm slot follows it |
| `memory_overcommit` | 4 | Hosts run out of memory under load (lower), or sit idle with runs refused (raise) |
| `disk_overcommit` | 8 | Hosts run out of disk under load (lower), or refuse runs with disk to spare (raise) |
| `warm_pool` | 4 | First tool calls wait on a microVM boot (raise), or idle microVMs hold too much of the admission bound (lower; `0` runs all cold) |
| `warm_pool_retry_min_ms` | 100 | Initial retry backoff after a failed warm-pool start |
| `warm_pool_retry_max_seconds` | 30 | Maximum retry backoff between failed warm-pool starts (1 to 3,600) |
| `monitor_overhead_mib` | 64 | The host runs out of memory with every microVM admitted, because monitors hold more than this beside their guests (raise), or the bound refuses runs with memory to spare (lower) |
| `write_cache_mib` | 256 | Monitors are killed for memory during heavy disk writes (raise), or the host runs short of memory under write bursts (lower) |

#### `[tools]`

| Key | Default | Change it when… |
|---|---|---|
| `default_shell_timeout_seconds` | 10 | Commands without a timeout are cut off too early |
| `min_command_output_wait_ms` | 250 | Models poll running commands too often |
| `max_command_output_wait_ms` | 30,000 | Models wait too long for output from running commands |
| `default_command_yield_ms` | 10,000 | Default `exec_command` / `write_stdin` wait when the model omits `yield_time_ms` |
| `min_empty_stdin_wait_ms` | 5,000 | Shortest wait for an empty `write_stdin` poll |
| `max_shell_processes_per_run` | 64 | Runs need more interactive shells, or use too many |
| `protected_shell_processes` | 8 | Most recently used shell processes protected from Least Recently Used (LRU) eviction (strictly below `max_shell_processes_per_run`) |
| `default_command_output_bytes` | 40,000 | Default command output byte cap when the model omits `max_output_tokens` |
| `web_fetch_max_bytes` | 40,000 | Hard output byte ceiling for `web_fetch` |
| `default_file_read_lines` | 2,000 | File reads without a limit return too much or too little |
| `default_grep_matches` | 100 | Default match cap for `grep` |
| `default_grep_line_chars` | 500 | Per-line character truncation cap for `grep` |
| `default_ls_entries` | 500 | Default entry cap for `ls` |
| `default_find_entries` | 1,000 | Default path cap for `find` |
| `max_image_dimension_px` | 2,048 | Images reach the model too large or too blurry |
| `max_image_mib` | 5 | Images are refused as too large |
| `max_sleep_hours` | 12 | Runs need to sleep longer, or sleep too long |
| `default_subagent_wait_seconds` | 30 | Default `wait_agent` wait when the model omits `timeout_ms` |
| `max_subagent_wait_seconds` | 3,600 | Runs give up on slow subagents too soon |
| `max_open_subagents` | 6 | Runs need more subagents at once, or use too many |
| `max_subagent_depth` | 2 | You want subagents to start fewer levels of their own |
| `max_file_read_mib` | 8 | File tools refuse or cut files the model needs whole, or one read holds too much memory |
| `output_edge_kib` | 512 | Command output loses the middle the model needs, or each running command holds too much memory |
| `browser_timeout_seconds` | 30 | Browser readiness, navigation, and reap deadline (1 to 600) |
| `browser_snapshot_max_bytes` | 40,000 | Accessibility snapshot truncation ceiling in bytes |
| `max_validation_timeout_seconds` | 600 | Maximum `propose_change` validation timeout (1 to 3,600) |
| `candidate_snapshot_timeout_seconds` | 60 | Timeout for `propose_change` candidate tree snapshots (1 to 600) |
| `validation_output_max_kib` | 32 | Maximum retained validation command output in KiB (1 to 1,024) |

#### `[guest]`

The runner starts each sandbox's guest agent with these sizes and holds its own end of the link to the same.

| Key | Default | Change it when… |
|---|---|---|
| `max_frame_mib` | 64 | File writes are refused as longer than the guest agent reads, or a hostile sandbox could make the runner buffer too much |
| `call_timeout_seconds` | 30 | Per-Remote Procedure Call (RPC) deadline for host-to-guest agent calls (1 to 600) |

#### `[egress]`

| Key | Default | Change it when… |
|---|---|---|
| `connect_timeout_seconds` | 10 | Web fetches fail to connect to slow sites |
| `request_timeout_seconds` | 30 | Web fetches time out on slow sites |
| `max_redirects` | 20 | Lower the redirect ceiling for this runner |
| `max_secret_mask_mib` | 10 | Redirected downloads carrying many signed URLs are refused because the matcher that masks their secrets ran out of room |
| `max_response_mib` | 1 | Maximum outbound HTTP response body read and masked, in MiB (1 to 64) |
| `credential_refresh_margin_seconds` | 30 | Pre-expiry secret refresh lead (at least `request_timeout_seconds`, at most 3,600) |
| `host_subnet_cidr` | `10.69.0.0/16` | Host-side `/16` IPv4 subnet for sandbox egress collides with another private range |

#### `[recovery]` and `[context]`

| Key | Default | Change it when… |
|---|---|---|
| `recovery.transfer_timeout_seconds` | 60 | Per-object presigned PUT/GET request timeout (1 to 3,600) |
| `recovery.transfer_connect_timeout_seconds` | 5 | Per-object presigned PUT/GET TCP/TLS connect timeout (at most `transfer_timeout_seconds`) |
| `recovery.upload_concurrency` | 4 | Concurrent presigned object PUT fan-out per capture (1 to 64) |
| `recovery.upload_batch_mib` | 32 | Plaintext MiB ceiling buffered in one sealed upload batch (8 to 1,024) |
| `recovery.download_concurrency` | 8 | Concurrent presigned object GET fan-out and restore window size (1 to 64) |
| `recovery.pin_renew_lead_seconds` | 90 | Remaining pin lifetime triggering proactive renewal during capture or restore (1 to 3,600) |
| `context.safe_percent` | 95 | Safe physical context window fill ceiling in percent (91 to 99) |
| `context.retain_recent_groups` | 2 | Trailing action groups retained uncompacted verbatim (1 to 64) |
| `context.summary_output_tokens` | 2,048 | Maximum output tokens requested for compaction summaries (1 to 65,536) |
| `context.summary_max_bytes` | 32,768 | Maximum decoded compaction summary size in UTF-8 bytes (1 to 32,768) |

#### `[telemetry]` and `[telemetry.otlp]`

| Key | Default | Change it when… |
|---|---|---|
| `max_spans_per_run` | 256 | Long runs lose trace detail, or export too much |
| `max_spans_per_second` | 128 | Runner-wide span rate cap per monotonic second |
| `otlp.metrics_export_interval_seconds` | 60 | Seconds between runner metric collection and export |
| `otlp.trace_export_interval_seconds` | 5 | Maximum wait before exporting a partial span batch |
| `otlp.log_export_interval_seconds` | 1 | Maximum wait before exporting a partial log batch |
| `otlp.export_timeout_seconds` | SDK default | Optional override for each OTLP export request timeout (1 to 300) |
| `otlp.trace_queue_capacity` | 2,048 | Maximum queued spans across this runner |
| `otlp.trace_batch_size` | 512 | Maximum spans in one export batch |
| `otlp.log_queue_capacity` | 2,048 | Maximum queued log records across this runner |
| `otlp.log_batch_size` | 512 | Maximum log records in one export batch |
| `otlp.shutdown_flush_timeout_seconds` | 8 | Deadline for flushing buffered telemetry on runner shutdown |

### Boot checks

`agentsfleetd` refuses a bad file before it opens a socket, naming `AGENTSFLEET_CONFIG_FILE` with `UZ-STARTUP-001`.
`agentsfleet-runner run` prints the same code and exits before it exports telemetry or dials the daemon.

| Binary | Refused | Why |
|---|---|---|
| both | an unknown key or section, including the retired `[maintenance]`, `[inference]`, `[authoring.turn]`, `[fleets]` and `[setup]` daemon sections | a typo must not pass as a default |
| both | a count, size or timeout of `0` | zero disables the limit it names |
| both | a default above its ceiling: page sizes, wake queue sizes, `min_connections` above `max_connections` | the default could never be served |
| both | `small_model_max_tokens` at or above `large_model_min_tokens` | the model classes would overlap |
| both | a URL that is not absolute HTTP or HTTPS, or that embeds a user or password | credentials never ride a URL |
| daemon | `max_in_flight_requests` or `max_sse_streams` over 65,536; `max_concurrent_recovery_assignments` over 64 | bounds on one process |
| daemon | `drain_timeout_seconds` under 6; `background_task_join_timeout_seconds` at or below `[telemetry.otlp] shutdown_flush_timeout_seconds` | shutdown needs time to finish in-flight work and flush telemetry |
| daemon | `max_message_mib` over 32; `max_control_message_mib` over 2 | the runner frame sizes |
| daemon | `ttl_seconds` outside 29 to 3,600, `funds_check_ticks × heartbeat_interval_seconds >= ttl_seconds`, or an uncordon time outside the heartbeat and offline times | a lease must outlive several heartbeats and funds checks |
| daemon | a heartbeat above the least of 24 seconds, `ttl_seconds` − 28, `ttl_seconds` / 3 − 1 and half the offline time − 1 | each heartbeat is also the run's renewal round |
| daemon | `max_udp_payload_bytes` outside 1,200 to 65,507; a control buffer under 12 MiB; a data buffer under 64 MiB | the network path and the largest frame |
| daemon | `lock_max_attempts` over 1,000, or attempts × `lock_retry_interval_ms` over 300,000 | a migration wait must end |
| daemon | `[outbound.retries]` over 10 attempts or a backoff over 30,000 ms; `[outbound.claims] renew_interval_seconds` above one third of `ttl_seconds` | retries and claim leases must stay bounded |
| daemon | `[connectors.qstash]` tries that cannot end inside `call_budget_seconds` or `sync_fence_seconds`, or `initial_backoff_ms` above `max_retry_delay_ms` | the schedule service's call budget and fence lease |
| daemon | `[auth]` lifetimes over one day, `capability_cache_ttl_seconds` above `capability_stale_grace_minutes`, provider calls over 60 seconds, or more than 10 wrong codes | each would weaken sign-in |
| daemon | `installation_token_ttl_minutes` over 60 | GitHub's own ceiling |
| daemon | partial `[checkpoint.storage]` identity (setting only some of `endpoint`, `bucket`, `credential_name`) | R2 storage identity must be complete or absent |
| runner | `min_command_output_wait_ms` above `max_command_output_wait_ms`; `default_command_yield_ms` outside `[min, max]`; `min_empty_stdin_wait_ms` above `max_command_output_wait_ms`; `[egress] connect_timeout_seconds` above `request_timeout_seconds`; `[egress] credential_refresh_margin_seconds` below `request_timeout_seconds`; `[recovery] transfer_connect_timeout_seconds` above `transfer_timeout_seconds` | ordering and lifetime bounds must agree |
| runner | `default_shell_timeout_seconds` over 2,147,483 | the longest timer tokio holds |
| runner | `protected_shell_processes` at or above `max_shell_processes_per_run` | eviction needs at least one evictable slot |
| runner | `max_subagent_depth` over 2; `[daemon] call_timeout_seconds` of 12 or less | nesting depth; a daemon answer needs time |
| runner | `max_activity_batches_held` under 2 | one batch in flight and one queued |
| runner | `[guest] max_frame_mib` under 7, or at most four thirds of `[tools] max_file_read_mib` | a full directory listing, and one file read sent as base64, must fit |
| runner | `[egress] host_subnet_cidr` not a valid `/16` IPv4 network (`a.b.0.0/16`) | sandbox `/30` slots carve cleanly out of one `/16` |
| runner | `[recovery] upload_batch_mib` under 8; `[context] safe_percent` outside 91 to 99; `[context] summary_max_bytes` over 32,768 | one full chunk, compaction headroom, and stored summary limit |

### Precedence

The runner reads only its file, and an unset runner key takes the constant in code.
Most daemon keys work the same way.

A few daemon keys also have an environment variable, shown in their Default column.
For those, the file wins, then the variable, then the constant (`config/values.rs`, `config/mod.rs`).

`[database]` is the exception, because deployments still set pool sizes in the environment.

| Order | Source |
|---|---|
| 1 | `[database.api]` or `[database.migrator]` |
| 2 | `DATABASE_POOL_SIZE`, `DATABASE_MIN_POOL_SIZE` and `DATABASE_ACQUIRE_TIMEOUT_MS`, in their `_API` or `_MIGRATOR` form |
| 3 | the same variables without a role suffix |
| 4 | `[database]` |
| 5 | the constant in code |

When nothing names `min_connections`, a quarter of the resolved pool stays open.

### Command-line interface and web app transport settings

The command-line interface (CLI) and web app read optional millisecond environment overrides for request deadlines and stream rotation. Unset or invalid values fall back to the defaults below.

| Surface | Variable | Default (ms) | Purpose |
|---|---|---|---|
| CLI | `AGENTSFLEET_HTTP_TIMEOUT_MS` | 30,000 | Per-request HTTP timeout when a command does not name a shorter deadline |
| Web app | `AGENTSFLEET_STREAM_HANDSHAKE_TIMEOUT_MS` | 30,000 | Server-Sent Events (SSE) upstream proxy handshake deadline |
| Web app | `AGENTSFLEET_STREAM_ROTATION_MS` | 240,000 | SSE upstream proxy connection rotation interval before hosting cutoffs |
| Web app | `AGENTSFLEET_APPROVAL_READ_TIMEOUT_MS` | 10,000 | Approval inbox and gate status read deadline |
| Web app | `AGENTSFLEET_PROXY_READ_TIMEOUT_MS` | 30,000 | Default read timeout for authenticated Next.js proxy GET requests |
| Web app | `AGENTSFLEET_PROXY_WRITE_TIMEOUT_MS` | 60,000 | Default mutation timeout for authenticated Next.js proxy and approval resolution writes |

Two daemon settings travel over the wire instead of being duplicated in client configuration:

- `agentsfleetd` advertises **`[server] sse_keep_alive_seconds`** in every SSE `hello` frame as `keep_alive_ms`. The web app scales its silence and stalled-reply thresholds to three times `keep_alive_ms` once `hello` arrives.
- `agentsfleetd` returns **`[runner.health] healthy_before_uncordon_seconds`** on platform and tenant runner detail responses so `agentsfleet runners show` renders the live return rule.

## Limits

- **No worker-count key.** A runner's worker count comes from the daemon.

## Related pages

- [Scaling](./scaling.md): sizing replicas, Postgres and runners
- [Observability](./observability.md): the telemetry keys in use
- [Runner protocol](./runner_protocol.md): run lease and heartbeat timing
- [Checkpoints](./checkpoints.md): the checkpoint keys
