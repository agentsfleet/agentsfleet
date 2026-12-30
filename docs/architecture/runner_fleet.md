---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# Runner fleet

If a turn stays queued, check the runner's [health](#runner-state), [capacity](#capacity-and-parked-sandboxes) and [eligibility](#placement) for that fleet.

## What it is

The daemon, `agentsfleetd`, assigns work to a host process called `agentsfleet-runner`.

| Question | Answer |
|---|---|
| What a runner holds | A runner token (`agt_r`), its assigned policy and the runs it is working on |
| What it never holds | A Postgres, NATS or vault credential |
| How it gets work | The daemon sends runs over one connection ([runner protocol](runner_protocol.md)) |
| Where its policy comes from | The daemon sends policy changes and includes the current policy in heartbeat replies |
| What stops a stale runner | A fencing token that rises with every assignment |
| What happens when it dies | Its heartbeat expires and another runner takes the turn |

```text
+- PLATFORM ----------------------+          +- HOST: bare metal or a VM ------------+
| agentsfleetd                    |  native  | agentsfleet-runner                    |
|  owns Postgres, NATS, vault     |<-------->|  supervisor: stream, agent loop       |
|  assignment, fences, heartbeats |  stream  |  one sandbox per run for tool calls   |
+-------------+-------------------+   agt_r  +---------------------------------------+
              |
   Postgres . NATS . vault  (never reachable from a host)
```

A fleet has its own conversation, memory and access. See `scout` in [the fixture fleets](../../tests/fixtures/fleets/README.md).

A [lane](thread_model.md#loopsthreads-and-runnerparks) holds work that must run in order. Each lane allows one active attempt at a time. A fleet can answer a chat message while a durable task runs in a separate lane.

## Why it exists

Runners host code from different tenants. The platform keeps datastore credentials off those hosts, so a compromised runner cannot connect directly to Postgres, NATS or the vault.

When a runner stops reporting, another eligible host can take over after the assignment expires.

Two checks govern changes to `runner.runners`, `loops.runs` and `loops.threads`.

| Layer | Mechanism | Answers |
|---|---|---|
| Application authorization | Token scopes such as `runner:register` | Which caller may enroll or manage runners |
| Datastore identity | The `api_runtime` Postgres role | Which process writes the rows |

The daemon writes every `runner.*` row for the runner. Postgres has no `runner_runtime` role because runners never connect to it.

## How it behaves

### Registering a runner

An operator with `runner:register` registers the host and installs the token. Choose a machine name for `<HOST_ID>` and a policy file for `<POLICY_FILE>`. For `<TOKEN_FILE>`, choose a new file in a private directory.

```bash
agentsfleet platform runners register --host-id <HOST_ID> --policy <POLICY_FILE> --token-out <TOKEN_FILE>
```

```text
<varies>
```

The command calls `POST /v1/admin/runners` and saves the token once in an owner-only file. The daemon stores only its hash.

If registration returns `409`, check `Location` for the existing runner. An operator with `runner:write` can rotate its token with `agentsfleet platform runners rotate-token`. The old token fails its next authentication.

Set the token and [stream settings](runner_protocol.md#settings-and-certificates) in the host environment. The host needs no bootstrap credential or local policy. Revoking the runner sets its status to `revoked`.

### A tenant's own runner

A tenant with `runner:tenant` can register a host using `agentsfleet runners register`. The command calls `POST /v1/tenants/me/runners`. The runner keeps that owner for its lifetime.

A tenant runner accepts only its owner's fleets that use the owner's model key. This keeps the platform key off tenant hosts.

```text
                              runner's tenant
work of tenant T              none (platform)    T          U (another tenant)
fleet on the platform model   taken              refused    refused
fleet on T's own model        taken              taken      refused
```

The daemon checks ownership when it selects candidates, assigns work and finally issues the run under the host lock. If that last check fails, look for `runner_placement_refused` (`UZ-RUN-027`).

Labels guide placement and grant no access. A platform administrator can cordon, drain, revoke or relabel a tenant runner. Only the tenant can rotate its token (`UZ-RUN-026`).

### Assigned policy and capability

The daemon stores the sandbox tier, network policy, registry allowlist, worker count and durable-task switch on the runner row.
An operator can change them with `agentsfleet platform runners update --policy`.

The daemon sends the updated policy over the [runner connection](runner_protocol.md#opening-handshake).
Heartbeat replies also include the current policy.

At startup, the runner checks its Linux control groups (cgroups), `/dev/kvm`, the toolbox filesystem and outbound network controls. Every heartbeat sends a [capability report](../../rustd/crates/protocol/af_wire/src/runner/capability.rs) with `engine: firecracker` and `isolation: hardware_vm`. Until the first report, the daemon [sets `degraded_reason`](../../rustd/crates/daemon/afd_runner/src/reconcile.rs).

| Field | Values |
|---|---|
| `kvm` | `usable`, `denied` or `absent`: whether `/dev/kvm` opens for reading and writing |
| `sandboxes_max` | How many sandboxes the host can offer after accounting for memory, disk and any prestarted sandboxes |
| `durable_tasks_v1` | `true` when the build supports fenced task work and workspace handoff; omitted when false |
| `build_id` | The 64-character source digest compiled into the runner; absent for an unbound build |

The daemon trusts a `hardware_vm` report to cover filesystem isolation, system call filtering, resource limits and process containment. It relies on the guest kernel for isolation without checking each Linux mechanism itself.

If the runner fails to start, run [`agentsfleet-runner probe`](../../rustd/crates/runner/main/src/probe.rs) on the host. The JSON output includes the report and each [self-test](../../rustd/crates/runner/afr_supervisor/src/capability/mod.rs). Exit code zero means the host passed Firecracker's startup checks.

Check `cgroup_controllers`, `kvm`, `nftables` and `toolbox_filesystem`. The host needs all required controllers, a usable Kernel-based Virtual Machine (KVM) device, working network filters and the toolbox filesystem. With a state directory, the probe also checks `workspace_direct_io`.

`agentsfleet platform runners list` and `show` display the latest engine and [host facts](../../rustd/crates/runner/afr_supervisor/src/capability/host.rs) from the runner row. Each heartbeat reports available processors, total memory and free space on the sandbox filesystem in `host`. Only Linux builds report memory, using `sysinfo(2)`.

The daemon skips a runner if its row is unreadable or shows degraded health. A runner also refuses work if it cannot read its policy. Changing policy makes the daemon recheck the saved report, so a missing report still blocks assignments.

Current runs keep their original policy. If you change the heartbeat interval, the host receives it in the welcome message when it reconnects.

If `task_start` or `task_input` is missing, check the [durable tasks](durable_tasks.md) switch. Turning it off removes both tools and stops new durable runs.

### Sandbox tiers

The [sandbox tier](../../rustd/crates/protocol/af_wire/src/runner/mod.rs) names the engine the policy requires. The only tier, `firecracker`, requires Linux with a usable KVM device. On a Mac, run the runner inside a Linux virtual machine.

If the engine reads `unknown` and the reason reads `no capability report`, the daemon is waiting for the first report. That report clears the missing-report warning.

The [runner build and `--engine` flag](runner_execution.md#sandbox-engines) select the engine. The [egress policy](runner_execution.md#network-egress) controls which destinations a sandbox can reach.

### Runner state

An `active` runner can still be offline or in quarantine. Check operator intent, quarantine and liveness separately, then use the event history to see what changed.

| Fact | Where it lives | Values |
|---|---|---|
| Operator intent | `runner.runners.status` | `active`, `cordoned`, `draining`, `drained`, `revoked` |
| Automatic quarantine | `runner.runners.cordon` JSONB (`reason`, `cordoned_at`, `healthy_since_at`) | `missed_heartbeats` |
| Liveness | Derived on read from `last_seen_at` and live runs | `registered`, `online`, `busy`, `offline` |
| History | `runner.history`, append-only | `runner_registered`, `runner_online`, `run_acquired`, `run_released`, `runner_revoked` and more |

Registration sets `last_seen_at = 0`. Until the first connection, the runner appears as `registered`. Failed authentication matches no runner row and leaves the state unchanged.

When a connection ends without a replacement, the daemon [checks for silence](../../rustd/crates/daemon/afd_runner/src/silence.rs) 135 seconds after the last heartbeat by default.
If the runner remains silent, the daemon records `runner_offline` and cordons an `active` host.

Development and production lift this automatic cordon after 30 seconds of healthy heartbeats and record `runner_uncordoned`.
A gap of two heartbeat intervals restarts the count. An operator's cordon, drain or revocation stays in effect.

Use `agentsfleet platform runners uncordon <RUNNER_ID>` to lift a cordon or `undrain <RUNNER_ID>` to lift a drain. Each command returns only its matching state to `active` and records `runner_uncordoned` or `runner_undrained`. You cannot reverse a revocation.

With `runner:read`, copy `<RUNNER_ID>` from `agentsfleet platform runners list`. Inspect that host from the command-line interface (CLI).

```bash
agentsfleet platform runners show <RUNNER_ID>
```

```text
<varies>
```

Under `agentsfleet platform runners`, use `history <RUNNER_ID> --event-type runner_cordoned,runner_uncordoned` to trace cordons. Use `runs <RUNNER_ID>` to see which runs the host took.

### Capacity and parked sandboxes

The daemon sends `worker_count`, which is 1 or more. To assign work, it locks the runner row, counts live runs and inserts the new run in one transaction. A parked sandbox holds no worker.

The runner sets its [credits](../../rustd/crates/runner/afr_supervisor/src/downlink/running.rs) to the lower of `worker_count` and `sandboxes_max`.
Memory or disk limits can stop new assignments even when workers are free.

If `worker_count` falls below the number of live runs, the daemon stops new assignments until active runs finish. See [Concurrency](concurrency.md) for lock order.

A chat run that completes or goes to sleep can leave a [parked sandbox](runner_execution.md#workspace-between-runs) for the fleet's next run.
Once the daemon accepts the report, `[runner.sandboxes] max_idle_park_seconds` limits the wait to 600 seconds by default.
Durable tasks restore their own workspaces from checkpoints.

Each heartbeat lists the fleets with parked sandboxes. Other runners skip those fleets while the host stays active, healthy and within the offline deadline.

The [runner](../../rustd/crates/runner/afr_supervisor/src/downlink/policy/mod.rs) lists every parked sandbox and records which reports have settled.
It acts on a heartbeat release only if the same settled run still owns the sandbox.
This keeps a delayed reply from discarding files that the next run saved.

When the daemon assigns a new chat turn to that runner, it removes the park record.

A heartbeat can omit a newly parked sandbox while the report travels on a separate stream. The daemon allows at least the stream answer timeout before clearing an omitted entry. A closing heartbeat clears it immediately.

During the [handoff](../../rustd/crates/daemon/afd_runner/src/sql/parked/reconcile_parks.sql), the daemon protects the sandbox while that runner holds the live assignment.
If a report acknowledgement went missing and the retry finds no park receipt, the runner waits for reconciliation for up to 45 seconds, the default host heartbeat lifetime. Only a fresh assignment with permission to resume can take that sandbox.

The host can reuse an unexpired sandbox if it handled the fleet's last run and the turn is new. A retry after a lost assignment needs a fresh sandbox. If reuse fails, any eligible runner can start fresh.

### Placement

The daemon [chooses a ready lane](../../rustd/crates/daemon/afd_fleet/src/run/sql/run/claim_ready_lane.sql) and takes its oldest waiting turn.
An ordinary pass ranks eligible chat lanes first. Within each group, it applies these preferences in order.

1. A chat lane with a sandbox parked on this runner.
2. The lane named by the wake notification.
3. A lane whose last run used this runner.
4. The earliest `ready_at`, with the lane identifier breaking ties.

Concurrent assignments skip rows another assignment has locked. If the daemon finds no ready lane, it also [checks for expired work](../../rustd/crates/daemon/afd_fleet/src/run/sql/run/select_ledger_candidates.sql).

During [recovery](#recovery-after-a-lost-wake), the daemon takes the oldest eligible turn at the front of a lane. It ignores which runner last handled the work.

For a skipped fleet, check that the runner's labels include every `required_tags` entry. Under the host lock, the daemon rechecks tenant ownership, cordon state and capacity.

A wake notification changes which lane the daemon checks first.
The [Postgres queue](datastore_scaling.md#the-hot-active-turns-and-ready-lane-queue) keeps the work even if the notification goes missing.

### Failure recovery model

Each assignment increases the lane's fencing token, a number that identifies the current attempt. When the daemon saves a result, the same database statement rejects a stale token with `UZ-RUN-005`.

| Failure | Recovery | Guard |
|---|---|---|
| Runner dies mid-run | A later assignment takes the unsettled turn after the 45-second heartbeat TTL expires | The turn's fence rises; the old runner cannot write |
| A turn's runs keep lapsing | After three runs (`CH10`), the next assignment ends the turn as `fleet_error` with `run_expired` | The same transaction settles the turn, so the fleet's next turn can run |
| Wake notification lost | [The turn waits for the next event](datastore_scaling.md#when-a-signal-is-lost) | The turn is already committed in Postgres |
| The host filled up, the assignment expired or placement changed before the run started | The daemon releases the assignment and asks the scheduler to check this fleet again | Check `reason` in `run_assignment_lost`. A failed insert also records host capacity. |
| Report fails before commit | The runner retries the report | The daemon retains any model usage it already acknowledged |
| Report answer lost | The runner retries and gets the stored outcome | A repeated report adds no usage |
| Sandbox build fails | The turn keeps going; sandbox calls answer `sandbox_unavailable` | Nothing runs outside a sandbox |
| Admission check fails | The run reports `fleet_error` as `startup_posture` before the turn runs | Egress and checkout plans are checked first |

Every chat attempt counts toward the default three-run limit, regardless of how it ended.
[Durable tasks](durable_tasks.md#recovery-after-worker-loss) follow their own recovery rules.
Runs that use a platform key also need [enough credit](billing.md#how-a-run-is-charged) to start.

The replacement restores the turn's latest checkpoint when resume is on ([checkpoints](checkpoints.md)). The [runner protocol](runner_protocol.md#host-connection-heartbeat-and-streaming-usage) owns the heartbeat timing.

### Recovery after a lost wake

The daemon [checks for missed work](datastore_scaling.md#when-a-signal-is-lost) in response to events. A message bus gap, lag or unreadable notification triggers a recovery pass. Opening or losing a wake subscription also triggers a pass.

When a connection ends with active runs, the [gateway](../../rustd/crates/daemon/afd_gateway/src/connection/departure/mod.rs) schedules recovery at the earliest run or connection deadline.
At startup, it checks the [earliest future run deadline](../../rustd/crates/daemon/afd_gateway/src/scheduler/lapse/select_outstanding_run_expiry.sql).
Opening the wake subscription covers runs that already expired.

```text
recovery wake -> scheduler/recovery/drain.rs
                 queue of connected runners with free workers
                   |  up to 8 concurrent assignments, one per connection
                   v
                 oldest compatible turn first
                 issued + credit left  -> that runner rejoins the queue's tail
                 empty or uncertain    -> skip that runner for this pass
```

The gateway can make eight recovery assignments at once by default (`[runner.scheduling] max_concurrent_recovery_assignments`). A busy runner keeps its request until a worker becomes free. Only a [scan that finds no work](../../rustd/crates/daemon/afd_gateway/src/scheduler/recovery/drain.rs) clears the request.

### Fleet configuration freshness

The daemon [builds each run's policy](../../rustd/crates/daemon/afd_fleet/src/policy/build/mod.rs) from fleet settings, workspace access and fleet restrictions.
Changes apply to the next assignment on any replica.
A run in progress keeps its original policy.

### Run history

Use `GET /v1/admin/runners` and its sub-routes to inspect runs and lifecycle events. The daemon computes liveness when you read the record and omits token hashes.

If a finished run has null fleet and turn fields, the daemon may have purged the fleet. Check `destination` to find out whether you can still open it.

In the dashboard, **Runs** shows one row per run. **Activity** shows lifecycle events only. For per-runner counters, see [observability](observability.md).

## Limits

- Labels narrow the set of eligible hosts. The scheduler cannot add hosts or interrupt a live run to make room for another.
- Before maintenance, let active runs finish and confirm that the daemon accepted their results. Both cordon and drain can interrupt work because they block authentication, host heartbeats and reports with `UZ-RUN-035`.
- The runner stays alive and retries the connection at least every 30 seconds. It resumes work when the operator lifts the restriction. Revocation returns `UZ-RUN-009` and stops the runner.
- A `draining` runner stays in that state until an operator intervenes. No automatic transition or operator action sets `drained`.
- Operators decide which hosts to trust. A compromised runner can send a false capability report.
- The daemon retains finished runs and runner events. When a connection expires, it marks the affected active attempts as `expired`.
- If every runner is down, work waits in Postgres until capacity returns.

## Related pages

- [Runner protocol](runner_protocol.md): the stream, heartbeats and refusals
- [Runner runtime](runner_execution.md): the supervisor, sandbox, network and credentials
- [Checkpoints](checkpoints.md): what a replacement runner restores
- [Data flow](data_flow.md): one turn end to end, live activity, steer, archive and delete
- [Memory](memory.md): what a fleet remembers and how a run carries it
- [Concurrency](concurrency.md): lock order for assignment and heartbeats
- [Billing](billing.md): how streaming usage and reports charge the payer
- [Observability](observability.md): per-runner metrics and logs
