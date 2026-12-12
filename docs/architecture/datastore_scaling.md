---
type: explanation
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Datastores: Postgres facts and NATS signals

## What it is

A runner can miss a notification about a build that the API already accepted.
To find that build, [check the queue in Postgres](#the-hot-inbox-and-ready-lane-queue).
The NATS message bus carries notifications and keeps no history.

`agentsfleetd` stores durable records in Postgres.
When an update depends on the previous value, Postgres checks and changes it in one operation.
The daemon uses Core NATS with JetStream, its key-value store and its object store disabled.

| Fact | Store | Copies, and how they are repaired |
|---|---|---|
| A message accepted, in order | `loops.inbox` (pruned on settle into `loops.messages`) | The runner's pending input, re-read on `Down::InboxReady` or before each model call |
| A run assigned, and its fence | `loops.threads`, `loops.runs`, `runner.parks` | The runner connection, rebuilt from Postgres on reconnect |
| A message folded into a live run | `loops.inbox.input_run_id`, `input_fence` | None |
| A host-connection heartbeat deadline | `runner.connections.heartbeat_expires_at` | None |
| Scheduled crons, agent sleep timers, and liveness sweeps | `loops.timers` | None; `af.timers.wake` only nudges `TimerDispatcher` early |
| Usage and money | Strictly append-only `billing.usage_events`, `billing.usage_daily`, `billing.wallets` | Settled synchronously by `billing.usage_events_settle()` trigger |
| An outbound reply owed | `loops.deliveries` | None; a NATS ping only wakes a worker |
| An OAuth connector nonce | `connector.oauth_nonces` | None |
| A question or access request awaiting a person | `fleet.approvals` | None |
| Live tail, wake-ups, runner commands | Core NATS subjects | Lossy; [When a signal is lost](#when-a-signal-is-lost) names each cost |

## Why it exists

A lost bus node must cost latency, never accepted work or an owed reply.
Keeping every fact in Postgres makes that true.
A viewer backfills from `loops.inbox` and `loops.messages`, and a worker claims from `loops.deliveries`.

## How it behaves

### Connecting to NATS

Each `agentsfleetd` process opens one NATS connection at startup (`afd_bus/src/nats/mod.rs`).
`NATS_URL` lists initial server addresses separated by commas.
All addresses use the same username and password (`afd_bus/src/nats/config.rs`).

If `NATS_URL` is missing or malformed, startup fails with `UZ-STARTUP-001`.
If no server answers within the five-second connection timeout, look for `UZ-STARTUP-004`.
That code also covers a server with JetStream enabled, no cluster, no header support or too little space per message.

For a `max_payload` error, check that the server accepts at least 128 kibibytes (KiB) per message (`afd_bus/src/nats/preflight.rs`).
The largest frame combines a 64 KiB batch of live updates (`afd_bus::TAIL_BATCH_BYTES`) with 64 KiB for its envelope.
The NATS default of one mebibyte (MiB) fits both.

### Deployment

| Lane | Nodes | Where |
|---|---|---|
| Production | Two, in the Fly app `agentsfleet-nats-prod` | `iad`, no volume (`deploy/fly/nats-prod/fly.toml` and `NATS_MACHINES` in `.github/workflows/release.yml`) |
| Development | Two, in the Fly app `agentsfleet-nats-dev` | `iad`, no volume (`NATS_MACHINES` in `.github/workflows/deploy-dev-fly.yml`) |
| Local and test | Three compose nodes, `ant`, `bee` and `elk`, routed as one cluster | `docker-compose.yml` |

Deployment starts NATS before the daemon.
`scripts/ensure_fly_app.sh` waits for each NATS machine to pass `/healthz`.
The daemon uses `nats://` on Fly's private network, where WireGuard encrypts traffic.

The Rust client uses `async-nats` 0.53.0 with default features disabled (`rustd/Cargo.toml`).
That build excludes the JetStream module.

### The hot inbox and ready-lane queue

Unsettled inputs live in `loops.inbox`, keeping the working queue tiny while settled history appends into `loops.messages`.
Intake writes a row with `afd_turns/src/sql/admit_one.sql` without locking `fleet.fleets`, rejects mismatched `payload_digest` replays with HTTP 409, cancels matching `loops.timers`, sets `loops.threads.ready_at` when idle (or pushes `Down::InboxReady` when active), and broadcasts `Subject::LaneReady` (`af.lane.ready`).

The row commits before any wake is published, so a failed publish loses no accepted work.
Every replica with matching idle runner capacity wakes on broadcast `Subject::LaneReady`, a detected bus gap, or a runner reporting free credits, and claims disjoint rows from `idx_threads_ready_schedule` via `FOR NO KEY UPDATE SKIP LOCKED` (avoiding cross-replica drop hazards of queue groups when runner tags vary).
No timer polls Postgres for waiting turns; a silently lost wake leaves the lane ready until the next wake or capacity update.

No per-fleet cap exists.
A deployment ceiling, `[fleet.turns] max_queued_turns` in [the configuration reference](./config_reference.md), bounds the total.

The daemon commits the turn before broadcasting `Subject::LaneReady` (`af.lane.ready`).
For an active lane, the runner receives `Down::InboxReady`.
Settlement moves the turn from `loops.inbox` to `loops.messages`.

Replicas check for work after a broadcast, a detected gap or a runner reporting free capacity.
Each replica uses `idx_lanes_ready_schedule` to find work for its runners.
With `FOR NO KEY UPDATE SKIP LOCKED`, each replica skips lanes another replica has locked.

The [`[turns] max_queued_turns` setting](./config_reference.md) applies to the entire deployment.
Individual fleets have no separate queue limit.

Each replica estimates the backlog from its last sample plus the turns it has accepted since then.
It checks for a fresh count after 1,000 turns or five seconds, whichever comes first.
While refusing new turns, it checks every 500 milliseconds (`afd_turns/src/budget/ceiling/mod.rs`).

Replicas can accept more than the limit between samples.
[Data flow](./data_flow.md) traces how a runner receives a turn and reports the result.

### Timers and scheduled wakes

`loops.timers` stores one-shot agent timers, native recurring crons and system sweeps inside Postgres, with no external scheduler service.
The system sweeps are `wait_recheck`, `expiry_reaper`, `approval_sweep` and `head_refresh_retry`.

`TimerDispatcher` (`afd_cron/src/timer/dispatcher.rs`) reads `MIN(fire_at)` over active rows and sleeps until the exact earliest due instant — or indefinitely when no timer is active (0 idle SQL queries).

Every writer that inserts or reschedules a timer publishes a best-effort `af.timers.wake` hint on NATS, debounced at 100 ms per replica.
Sub-second timers wake promptly without polling, and NATS reconnect delivers `Received::Gap` so a dropped wake still drains immediately.

### Outbound replies

The report writes a `loops.deliveries` row in its transaction, then publishes `af.delivery.wake`.
A worker claims the head row of each `(provider, workspace_id)` lane with `FOR UPDATE SKIP LOCKED` (`afd_outbound/src/delivery/sql/claim_heads.sql`).

A delivery lane groups replies by provider and workspace.
The worker claims the first row in each lane with `FOR UPDATE SKIP LOCKED` (`afd_outbound/src/delivery/sql/claim_heads.sql`).
A claim lasts 30 seconds, and the worker renews it every 10 seconds (`afd_outbound/src/delivery/mod.rs`).

The worker checks for replies at startup, on a signal and when a lane finishes.
It also checks once when another worker's earliest claim expires.
Up to eight deliveries run at once, and each lane holds at most 32 jobs (`afd_outbound/src/lanes/mod.rs`).

### OAuth connector nonces

An OAuth connector nonce is a `connector.oauth_nonces` row that lives 600 s and is spent once by `DELETE … RETURNING`.
Nothing sweeps expired rows; every read refuses them by `expires_at`.
CLI logins use standard Clerk OAuth 2.0 (`PKCE` / `RFC 8628`) with zero Postgres session rows.

### When a signal is lost

Core NATS delivers a message at most once and sends no acknowledgement.
Use the subject name to find what the reader can recover from Postgres.

| Subject | A lost message costs | Backstop |
|---|---|---|
| `af.thread.<id>.items` | Frames missing on screen | A gap, then a backfill from Postgres |
| `af.lane.ready` (`Subject::LaneReady`) | Work waits for the next wake, a credit increase or a reconnect | The lane stays marked with `loops.threads.ready_at IS NOT NULL` and its turn stays in `loops.inbox` |
| `af.runner.<id>.cmd` | A cancel or folded input arrives late | The cancel mark on the run, and pending input read before each model call |
| `af.delivery.wake` | A reply waits for the next ping, a gap or a worker start | The row stays in `loops.deliveries` |
| `af.timers.wake` | A newly inserted timer waits until the next wake, gap, or earlier timer deadline | Every writer publishes `af.timers.wake`; NATS reconnect delivers `Received::Gap` |
| `af.memory.ingest.wake` | An enqueued memory ingest job waits until the next wake or gap | Row stays in `memory.ingest_jobs`; backoff retries and 60 s claim holds wake at exact `MIN(next_due)` |
| `af.checkpoint.maintenance.wake` | An orphan checkpoint purge waits until the next wake, gap, or due deadline | Row stays in `runner.checkpoint_purges`; wakes at exact `MIN(next_due)` |
| `af.tenant.<id>.members`, `af.workspace.<id>.fleets` | An open stream keeps a stale viewer or fleet set | A gap makes every stream re-read; each booting daemon publishes one |

When the adapter detects missing messages, it sends subscribers a `Gap` signal.
The signal tells each subscriber to read the latest state from Postgres.

- **Reconnect.** After the client connects to another server, each local subscription receives one `Gap`.
- **Slow reader.** The client cannot identify the reader that fell behind, so every subscription on that client receives a `Gap`.
- **Failed or recent send.** After reconnecting, the adapter marks subjects with failed sends or messages sent in the previous two seconds (`afd_bus/src/nats/debt.rs`).

Until the adapter sends these markers, it rejects new messages so readers see the gap first.
If more than 4,096 subjects need markers, one `af.bus.gap` message tells every process to reread Postgres.

### Readiness

After startup, inspect the `queue` field on `/readyz` (`rustd/crates/daemon/main/src/probes.rs`).
The daemon can return HTTP 200 with `queue` set to `false` while Postgres still accepts messages.

Restarting NATS leaves accepted work in Postgres.
A deployment replaces application processes, never either datastore.

## Limits

- A host crash or network split can leave a connection looking healthy for two to three minutes.
  The client waits for two unanswered pings 60 seconds apart.
  Messages outside the two-second window can go missing without a marker until the viewer reloads.
- The local cluster runs three nodes on one host. It tests a single node failure, but a host failure would stop all three.
- External services have their own retry limits. Delivery to those services can repeat.
- One million stored fleets is an unmeasured target.
  Report stored fleets, active fleets, concurrent runs and runner processes separately.

## Related

- [Sizing replicas, Postgres and runners](./scaling.md)
- [Assignment, results and live updates](./data_flow.md)
- [Turn, run and delivery tables](./thread_model.md)
- [Shared development and `AGENTSFLEET_DEV_NAMESPACE`](../development.md#shared-development-worktrees)
- [Test isolation on shared datastores](./testing.md)
- [Client events and server information in async-nats](https://docs.rs/async-nats/0.53.0/async_nats/)
