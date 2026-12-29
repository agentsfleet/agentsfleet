---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# How Postgres and NATS handle queued work

If a runner misses a notification, the accepted turn [stays in Postgres](#the-hot-active-turns-and-ready-lane-queue).
The NATS message bus keeps no history.

## What it is

`agentsfleetd` stores durable records in Postgres.
When an update depends on the previous value, Postgres checks and changes it in one operation.
The daemon uses Core NATS with JetStream, its key-value store and its object store disabled.

| Fact | Store | Copies, and how they are repaired |
|---|---|---|
| A message accepted, in order | `loops.active_turns` (pruned on settle into `loops.done_turns`) | The runner's pending input, re-read on `Down::InboxReady` or before each model call |
| A run assigned, and its fence | `loops.threads`, `loops.runs`, `runner.parks` | The runner connection, rebuilt from Postgres on reconnect |
| A message folded into a live run | `loops.active_turns.input_run_id`, `input_fence` | None |
| A host-connection heartbeat deadline | `runner.connections.heartbeat_expires_at` | None |
| Scheduled crons, agent sleep timers, and liveness sweeps | `loops.timers` | None; `af.timers.wake` only nudges `TimerDispatcher` early |
| Charges | Append-only `billing.usage_events` | The [billing trigger](./billing.md#how-a-run-is-charged) updates `billing.usage_daily` and `billing.wallets` in the same transaction. |
| An outbound reply owed | `loops.done_app_turns` | None; a NATS ping only wakes a worker |
| An OAuth app nonce | `app.oauth_nonces` | None |
| A question or access request awaiting a person | `fleet.approvals` | None |
| Live tail, wake-ups, runner commands | Core NATS subjects | Lossy; [When a signal is lost](#when-a-signal-is-lost) names each cost |

## Why it exists

When a NATS node fails, workers can recover pending work from the database.
A viewer reloads missing turns from `loops.active_turns` and `loops.done_turns`.
A delivery worker claims outstanding replies from `loops.done_app_turns`.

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

### The hot active-turns and ready-lane queue

The daemon keeps pending turns in `loops.active_turns` and moves completed turns to `loops.done_turns`.
The [intake statement](../../rustd/crates/daemon/afd_turns/src/sql/admit_one.sql) cancels matching timers and sets `loops.threads.ready_at` for an idle lane.
It avoids locking `fleet.fleets`.

A retry with a different `payload_digest` returns HTTP 409.

After commit, the daemon broadcasts `Subject::LaneReady` (`af.lane.ready`).
For an active chat, the replica hosting that run sends `Down::InboxReady` to the runner.
Replicas with idle capacity [claim eligible lanes](./scaling.md#assignment-cost).

The scheduler also wakes on a bus gap or a change in runner capacity.
It never polls Postgres for waiting turns.
If a notification disappears without a gap marker, the lane waits for the next signal.

No per-fleet cap exists.
A deployment ceiling, `[fleet.turns] max_queued_turns` in [the configuration reference](./config_reference.md), bounds the total.

Each replica estimates the backlog from its last sample plus the turns it has accepted since then.
It checks for a fresh count after 1,000 turns or five seconds, whichever comes first.
While refusing new turns, it checks every 500 milliseconds (`afd_turns/src/budget/ceiling/mod.rs`).

Replicas can accept more than the limit between samples.
[Data flow](./data_flow.md) traces how a runner receives a turn and reports the result.

### Timers and scheduled wakes

`loops.timers` stores one-shot agent timers, native recurring crons and system sweeps inside Postgres, with no external scheduler service.
The system sweeps are `wait_recheck`, `expiry_reaper` and `head_refresh_retry`.

[`TimerDispatcher`](../../rustd/crates/daemon/afd_cron/src/timer/dispatcher.rs) reads the earliest active deadline, `MIN(fire_at)`.
It sleeps until that time or a notification arrives.
With no timers, it waits for a notification without querying Postgres.

Writers publish `af.timers.wake` after adding or rescheduling a timer.
The dispatcher groups notifications that arrive within 100 milliseconds.
A NATS reconnect also triggers a check through `Received::Gap`.

### Outbound replies

The report writes a `loops.done_app_turns` row in its transaction, then publishes `af.delivery.wake`.
A delivery lane groups replies by `(provider, workspace_id)`, and the worker claims each lane's head row with `FOR UPDATE SKIP LOCKED` (`afd_outbound/src/delivery/sql/claim_heads.sql`).
A claim lasts 30 seconds, and the worker renews it every 10 seconds (`afd_outbound/src/delivery/mod.rs`).

The worker checks for replies at startup, on a signal and when a lane finishes.
It also checks once when another worker's earliest claim expires.
Up to eight deliveries run at once, and each lane holds at most 32 jobs (`afd_outbound/src/lanes/mod.rs`).

### OAuth app nonces

Each single-use OAuth value in `app.oauth_nonces` expires after 600 seconds.
The [callback query](../../rustd/crates/daemon/afd_app/src/sql/spend_oauth_nonce.sql) deletes the matching row and rejects expired values.
Unused expired rows have no scheduled cleanup.

### When a signal is lost

Core NATS delivers a message at most once and sends no acknowledgement.
Use the subject name to find what the reader can recover from Postgres.

| Subject | A lost message costs | Backstop |
|---|---|---|
| `af.thread.<id>.items` | Frames missing on screen | A gap, then a backfill from Postgres |
| `af.lane.ready` (`Subject::LaneReady`) | Work waits for the next wake, a credit increase or a reconnect | The lane stays marked with `loops.threads.ready_at IS NOT NULL` and its turn stays in `loops.active_turns` |
| `af.runner.<id>.cmd` | A cancel or folded input arrives late | The cancel mark on the run, and pending input read before each model call |
| `af.delivery.wake` | A reply waits for the next ping, a gap or a worker start | The row stays in `loops.done_app_turns` |
| `af.timers.wake` | A newly inserted timer waits until the next wake, gap, or earlier timer deadline | Every writer publishes `af.timers.wake`; NATS reconnect delivers `Received::Gap` |
| `af.memory.ingest.wake` | An enqueued memory ingest job waits until the next wake or gap | Row stays in `memory.ingest_jobs`; backoff retries and claim holds (three times `ingest_timeout_ms`, plus a minute) wake at exact `MIN(next_due)` |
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
