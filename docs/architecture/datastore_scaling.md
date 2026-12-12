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
| A message accepted, in order | `exec.inbox` (pruned on settle into `exec.messages`) | The runner's pending input, re-read on `Down::InboxReady` or before each model call |
| A run assigned, and its fence | `exec.lanes`, `exec.attempts`, `runner.parks` | The runner connection, rebuilt from Postgres on reconnect |
| A message folded into a live run | `exec.inbox.input_run_id`, `input_fence` | None |
| A host-connection lease deadline | `runner.connections.lease_expires_at` | None |
| Recurring schedules, sleep timers and checks for disconnected hosts | `thread.timers` | No copy. `af.timers.wake` tells `TimerDispatcher` to check the table early. |
| Usage and money | `billing.usage_events`, `billing.usage_settlement_queue`, `billing.credit_tranches`, `billing.credit_holds`, `billing.wallets` | `billing.settle_usage_events` applies charges in batches and keeps the original events. The worker waits two seconds between passes by default. |
| A reply waiting for delivery | `thread.deliveries` | No copy. A NATS message wakes the worker. |
| A device login, an OAuth nonce | `identity.device_sessions`, `connector.oauth_nonces` | None |
| A question or access request awaiting a person | `fleet.approval_gates` | None |
| Live updates, wake-ups and runner commands | Core NATS subjects | Messages can go missing. See [how each subscriber recovers](#when-a-signal-is-lost). |

## Why it exists

If a bus node fails, the dashboard may miss a reply that the fleet already finished.
The dashboard can fill gaps from `exec.inbox` and `exec.messages`.
A worker can still find replies it owes other services in `thread.deliveries`.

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

If the API accepted a build but it hasn't started, find its turn in `exec.inbox`.
Use `lane_id` to look up `exec.lanes.ready_at`.
A timestamp means the lane is ready for assignment.

Check the [bus connection](#readiness) and whether an idle runner matches the fleet's tags.
If a signal disappears silently, the turn waits for another wake or a change in runner capacity.
The 30-second [timer check](#timers-and-scheduled-wakes) covers `thread.timers` only.

The daemon writes each new turn to `exec.inbox` without locking `fleet.fleets` (`afd_turns/src/sql/admit_one.sql`).
The same transaction cancels matching timers and marks an idle lane ready.
If a retry has a different `payload_digest`, the API returns HTTP 409.

The daemon commits the turn before broadcasting `Subject::LaneReady` (`af.lane.ready`).
For an active lane, the runner receives `Down::InboxReady`.
Settlement moves the turn from `exec.inbox` to `exec.messages`.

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

Postgres stores one-time timers, recurring schedules and maintenance checks in `thread.timers`.
The maintenance checks are `wait_recheck`, `lease_reaper`, `approval_sweep` and `head_refresh_retry`.

`TimerDispatcher` reads `MIN(fire_at)` to find the next active timer (`afd_cron/src/timer/dispatcher.rs`).
It sleeps until that timer is due or 30 seconds pass, whichever comes first.

If a new schedule should run sooner, its writer publishes `af.timers.wake` on NATS.
Each replica combines signals arriving within 100 milliseconds and checks the timers early.
A lost signal leaves the timer in Postgres for the next check.

Replicas claim due rows with `FOR UPDATE SKIP LOCKED`.
Each replica skips timers another worker already holds.

### Outbound replies

When a build finishes but its reply never reaches the connected app, check `thread.deliveries`.
The daemon records the reply in the same transaction as the run result.
After that transaction commits, the daemon publishes `af.delivery.wake`.

A delivery lane groups replies by provider and workspace.
The worker claims the first row in each lane with `FOR UPDATE SKIP LOCKED` (`afd_outbound/src/delivery/sql/claim_heads.sql`).
A claim lasts 30 seconds, and the worker renews it every 10 seconds (`afd_outbound/src/delivery/mod.rs`).

The worker checks for replies at startup, on a signal and when a lane finishes.
It also checks once when another worker's earliest claim expires.
Up to eight deliveries run at once, and each lane holds at most 32 jobs (`afd_outbound/src/lanes/mod.rs`).

### Sessions and nonces

The daemon stores each device login in `identity.device_sessions`.
By default, each change of state starts a new 300-second window.
The fifth wrong code ends the session (`afd_tenant/src/session/store.rs`).

If a client loses the reply after redeeming a login, the same client can retry for 60 seconds by default.
The daemon checks the client's fingerprint before repeating the reply.

A connector uses a one-time value, or nonce, to match a sign-in reply to its request.
The daemon stores it in `connector.oauth_nonces` for 600 seconds and consumes it with `DELETE … RETURNING`.
Expired rows can remain in the database, but reads reject them by `expires_at`.

### When a signal is lost

Core NATS delivers a message at most once and sends no acknowledgement.
Use the subject name to find what the reader can recover from Postgres.

| Subject | A lost message costs | Backstop |
|---|---|---|
| `af.thread.<id>.items` | Frames missing on screen | A gap, then a backfill from Postgres |
| `af.lane.ready` (`Subject::LaneReady`) | Work waits for the next wake, a credit increase or a reconnect | The lane stays marked with `exec.lanes.ready_at IS NOT NULL` and its turn stays in `exec.inbox` |
| `af.runner.<id>.cmd` | A cancel or folded input arrives late | The cancel mark on the run, and pending input read before each model call |
| `af.delivery.wake` | A reply waits for the next ping, a gap or a worker start | The row stays in `thread.deliveries` |
| `af.timers.wake` | The dispatcher can sleep up to 30 seconds before checking a new timer. | The timer stays in `thread.timers`. The dispatcher checks `MIN(fire_at)` again when it wakes. |
| `af.tenant.<id>.members`, `af.workspace.<id>.fleets` | A stream may show outdated membership or fleet information. | Each daemon publishes a gap at startup. Streams reread their state when they receive it. |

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
