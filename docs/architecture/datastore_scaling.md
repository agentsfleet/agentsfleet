---
type: explanation
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Datastores: Postgres facts and NATS signals

## What it is

`agentsfleetd` uses two datastores.
Postgres holds every durable fact and every compare-and-swap change.
Core NATS, a message bus with JetStream, its key-value store and its object store all off, carries signals and stores nothing.

| Fact | Store | Copies, and how they are repaired |
|---|---|---|
| A message accepted, in order | `exec.inbox` (pruned on settle into `exec.messages`) | The runner's pending input, re-read on `Down::InboxReady` or before each model call |
| A run assigned, and its fence | `exec.lanes`, `exec.attempts`, `runner.parks` | The runner connection, rebuilt from Postgres on reconnect |
| A message folded into a live run | `exec.inbox.input_run_id`, `input_fence` | None |
| A host-connection lease deadline | `runner.connections.lease_expires_at` | None |
| Scheduled crons, agent sleep timers, and liveness sweeps | `thread.timers` | None; `af.timers.wake` only nudges `TimerDispatcher` early |
| Usage and money | Strictly append-only `billing.usage_events`, `billing.usage_settlement_queue`, `billing.credit_tranches`, `billing.credit_holds`, `billing.wallets` | Settled asynchronously every 2 s by `billing.settle_usage_events` |
| An outbound reply owed | `thread.deliveries` | None; a NATS ping only wakes a worker |
| A device login, an OAuth nonce | `identity.device_sessions`, `connector.oauth_nonces` | None |
| A question or access request awaiting a person | `fleet.approval_gates` | None |
| Live tail, wake-ups, runner commands | Core NATS subjects | Lossy; [When a signal is lost](#when-a-signal-is-lost) names each cost |

## Why it exists

A lost bus node must cost latency, never accepted work or an owed reply.
Keeping every fact in Postgres makes that true.
A viewer backfills from `exec.inbox` and `exec.messages`, and a worker claims from `thread.deliveries`.

## How it behaves

### Connecting to NATS

Each `agentsfleetd` process opens one NATS connection at boot (`afd_bus/src/nats/mod.rs`).
It reads `NATS_URL`: comma-separated seeds sharing one user and password in the userinfo (`afd_bus/src/nats/config.rs`).
An unset or malformed `NATS_URL` refuses boot as `UZ-STARTUP-001`.

Boot refuses, as `UZ-STARTUP-004`, a seed that does not answer within five seconds.
It also refuses a server that reports JetStream, no cluster, no headers, or a small `max_payload` (`afd_bus/src/nats/preflight.rs`).

The largest frame is 128 KiB: the live tail's 64 KiB batch (`afd_bus::TAIL_BATCH_BYTES`) plus a 64 KiB envelope.
NATS's default 1 MiB `max_payload` holds it.

### Deployment

| Lane | Nodes | Where |
|---|---|---|
| Production | Two, in the Fly app `agentsfleet-nats-prod` | `iad`, no volume (`deploy/fly/nats-prod/fly.toml`; `NATS_MACHINES` in `.github/workflows/release.yml`) |
| Development | Two, in the Fly app `agentsfleet-nats-dev` | `iad`, no volume (`NATS_MACHINES` in `.github/workflows/deploy-dev-fly.yml`) |
| Local and test | Three compose nodes, `ant`, `bee` and `elk`, routed as one cluster | `docker-compose.yml` |

The deploy workflows bring NATS up before the daemon.
`scripts/ensure_fly_app.sh` waits until every NATS machine passes `/healthz`, so a daemon never deploys against a bus that refuses it.
The daemon reaches NATS in plaintext `nats://` over Fly's private network, which WireGuard already encrypts.

The Rust client is `async-nats` 0.53.0 without default features, so its JetStream module does not compile (`rustd/Cargo.toml`).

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

No per-fleet cap exists.
A deployment ceiling, `[turns] max_queued_turns` in [the configuration reference](./config_reference.md), bounds the total.

The estimate refreshes every 1,000 turns or five seconds, and every 500 ms while it refuses (`afd_turns/src/budget/ceiling/mod.rs`).
Replicas can overshoot it between samples.
[Data flow](./data_flow.md) traces the assignment and report that follow.

### Timers and scheduled wakes

`thread.timers` stores one-shot agent timers, native recurring crons and system sweeps inside Postgres, with no external scheduler service.
The system sweeps are `wait_recheck`, `lease_reaper`, `approval_sweep` and `head_refresh_retry`.

`TimerDispatcher` (`afd_cron/src/timer/dispatcher.rs`) reads `MIN(fire_at)` over active rows.
It sleeps until the earliest due instant, for at most 30 seconds.

A writer that inserts or reschedules a timer publishes a best-effort `af.timers.wake` hint on NATS, debounced at 100 ms per replica.
Sub-second timers then wake promptly without polling.
If NATS drops the hint, the 30-second read still claims the row with `FOR UPDATE SKIP LOCKED`.

### Outbound replies

The report writes a `thread.deliveries` row in its transaction, then publishes `af.delivery.wake`.
A worker claims the head row of each `(provider, workspace_id)` lane with `FOR UPDATE SKIP LOCKED` (`afd_outbound/src/delivery/sql/claim_heads.sql`).

A claim lasts 30 s, and the holder renews it every 10 s (`afd_outbound/src/delivery/mod.rs`).
A worker claims at start, on a ping, when a lane finishes, and once when another holder's earliest claim lapses.
Up to eight deliveries run at once, and each lane holds at most 32 jobs (`afd_outbound/src/lanes/mod.rs`).

### Sessions and nonces

A device login is an `identity.device_sessions` row.
By default it lives 300 s, replays for 60 s and survives five wrong codes (`afd_tenant/src/session/store.rs`).

An OAuth nonce is a `connector.oauth_nonces` row that lives 600 s and is spent once by `DELETE … RETURNING`.
Nothing sweeps expired rows; every read refuses them by `expires_at`.

### When a signal is lost

Core NATS delivers each message at most once and acknowledges nothing.
Each subject has a Postgres backstop, or none is needed.

| Subject | A lost message costs | Backstop |
|---|---|---|
| `af.thread.<id>.items` | Frames missing on screen | A gap, then a backfill from Postgres |
| `af.lane.ready` (`Subject::LaneReady`) | Work waits for the next wake, a credit increase or a reconnect | The lane stays marked with `exec.lanes.ready_at IS NOT NULL` and its turn stays in `exec.inbox` |
| `af.runner.<id>.cmd` | A cancel or folded input arrives late | The cancel mark on the run, and pending input read before each model call |
| `af.delivery.wake` | A reply waits for the next ping, a gap or a worker start | The row stays in `thread.deliveries` |
| `af.timers.wake` | A newly inserted timer waits up to the 30 s `MIN(fire_at)` sleep cap | The row stays in `thread.timers` and claims on the next adaptive read |
| `af.tenant.<id>.members`, `af.workspace.<id>.fleets` | An open stream keeps a stale viewer or fleet set | A gap makes every stream re-read; each booting daemon publishes one |

The bus adapter turns every loss it can see into a `Gap` for the subscriber, which then reads Postgres.

- **Reconnect.** The client reconnects to another seed, and every local subscription receives one `Gap`.
- **Slow consumer.** Every subscription on that client receives a `Gap`, because the client hides which one fell behind.
- **Failed or recent publish.** After a reconnect, each subject published in the last 2 s gets one gap marker (`afd_bus/src/nats/debt.rs`).

Until those markers are sent, every publish fails at once, so no frame overtakes its gap.
Past 4,096 such subjects, one message on `af.bus.gap` makes every reader in every process re-read Postgres.

### Readiness

After startup, inspect the `queue` field on `/readyz` (`rustd/crates/daemon/main/src/probes.rs`).
The daemon can return HTTP 200 with `queue` set to `false` while Postgres still accepts messages.

Restarting NATS leaves accepted work in Postgres.
A deployment replaces application processes, never either datastore.

## Limits

- A node that dies silently, from a host crash or a network split, resets no connection.
  The client notices after two unanswered pings, 60 s apart, so in 2 to 3 minutes.
  Frames sent before the 2 s window in that span carry no gap; the viewer sees them at its next reload.
- The compose cluster runs three nodes on one host. It proves node loss, not host loss.
- External side effects keep their own retry limits; no exactly-once delivery to outside services is promised.
- One million stored fleets is a target with no measurement behind it.
  A report must state stored fleets, active fleets, concurrent runs and runner processes separately.

## Related

- [Scaling](./scaling.md): sizing replicas, Postgres and runners.
- [Data flow](./data_flow.md): assignment, report and the live tail end to end.
- [Thread model](./thread_model.md): the turn, run and delivery tables.
- [Development notes](../development.md#shared-development-worktrees): the shared local stack and `AGENTSFLEET_DEV_NAMESPACE`.
- [Testing](./testing.md): test isolation on the shared lane datastores.
- [async-nats](https://docs.rs/async-nats/0.53.0/async_nats/): the client's events and server information.
