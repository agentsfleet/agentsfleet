---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# Runner runtime and sandbox

The runner calls the model on the host and runs local commands in a Firecracker sandbox.
For a failed command, check [admission and startup](#one-run-end-to-end), the [tool policy](#tool-catalog) and [network access](#network-egress).

## What it is

The host runs [`agentsfleet-runner`](../../rustd/crates/runner/main/src/main.rs). Use `probe` to check the host and `run` to accept work.

Each sandbox runs [`agentsfleet-guest`](../../rustd/crates/guest/afg_entry/src/main.rs) inside a Firecracker virtual machine (VM). The guest agent ships only in the guest's initial filesystem (`initramfs`).

| Part | What it is |
|---|---|
| Supervisor | The trusted `run` process. It holds the stream, the agent loop, model keys and minted tokens |
| Engine | Builds a Firecracker microVM with its own kernel when a run needs a sandbox |
| Sandbox | Isolates a run's local tool calls from the host and other guests |
| Toolbox | A signed, read-only Debian filesystem image every sandbox runs on |
| Workspace disk | A per-run writable disk holding `/workspace` and `/tmp` |
| Parked sandbox | The workspace disk a host keeps after stopping a guest. The next eligible run boots a new guest on that disk. |
| Network | The runner's assigned policy: the public network, none, or an allowlist |

## Why it exists

A fleet can install packages, run build scripts and tests, or run Python that a model writes. Each sandbox has its own kernel to isolate programs from different tenants on the same host.

The supervisor runs the agent loop outside the sandbox. It keeps model keys, runner tokens and newly issued credentials out of the guest. Even a command triggered by malicious instructions cannot read those credentials from the sandbox.

## How it behaves

### Process model

```text
agentsfleetd ◄── native runner stream (af_wire) and fenced HTTP run verbs
   ▲
agentsfleet-runner (one binary on a VM or a bare-metal host)
 ┌ supervisor: trusted, outside every sandbox ──────────────────────────┐
 │ stream · heartbeats · pending reports in memory · fleet memory       │
 │ agent loop and model providers         (model keys live only here)   │
 │ tool router · secret scrub · activity frames · git clone · minting   │
 └───────────────┬──────────────────────────────────────────────────────┘
                 │ one agent link per run: vsock to the microVM
 ┌ sandbox: when needed ────────────────────────────────────────────────┐
 │ /            toolbox, read-only                                      │
 │ /workspace   the run's disk, writable                                │
 │ guest agent: processes on pipes or pseudo-terminals, file calls      │
 │ network per assigned policy · tenant processes run as uid 1000       │
 └──────────────────────────────────────────────────────────────────────┘
```

The guest kernel starts `agentsfleet-guest` as its first process. This server starts and stops commands, reads their output, sends input and handles file operations.

The runner talks to the guest over a virtual socket (vsock) using `af_guest_wire`. The runner binary links no guest crates.

Each tool call ends exactly once. When the run ends for any reason, the supervisor marks every open call `interrupted` and stops any remaining command sessions.

### One run, end to end

```text
Down::Run
  ├─ check      tools, provider route and requested reasoning effort
  ├─ wait       finish any earlier run on the same lane
  ├─ plan       check size, network access and repository checkouts
  ├─ run        start the agent loop with the supplied memory
  │  └─ build   prepare the sandbox in parallel if the tools need one
  ├─ finish     keep an eligible chat disk or stop the sandbox
  ├─ report     send tool records, then memory changes and timing
  └─ release    free discarded disks while live activity drains for up to 5 s

Host heartbeats continue until the daemon acknowledges the report.
```

For `startup_posture`, check the requested tools, provider, fleet memory and message size before looking for model output. The runner also checks whether it can resolve the allowed destinations and prepare the requested repositories. A failed check ends the run before the turn starts.

Before preparing a sandbox, the runner checks whether the model's request encoder accepts the selected reasoning effort.
If the encoder refuses it, the runner removes the field and checks the request again.
The turn reports that fallback separately from the answer.

This local check makes no inference request.
It does not retry a failed provider call.

The runner builds the sandbox while the model starts answering. A tool that needs the sandbox waits for the build.
The `run_completed` record shows that wait as `sandbox_wait_ms`.

If the build fails, the turn can continue, but sandbox tools return `sandbox_unavailable`.
The runner never moves a command onto the host. It cancels any unfinished build as soon as the turn ends.

The final report includes memory changes and the time spent on each part of the run. The worker keeps the report in memory and [retries delivery](runner_protocol.md#results-and-acknowledgements) until the daemon acknowledges it or rejects it permanently.

The runner sends model usage during the run and includes any unacknowledged lines in its final report.
Each provider request has its own line, with no limit on the number of lines.
The daemon [charges each line once](billing.md#how-a-run-is-charged), even if the runner sends it twice.

### Crates

Find runner code in `rustd/crates/runner/`. Runner crates import nothing from `daemon/` or datastore crates.

The guest agent uses `afg_` crates in `rustd/crates/guest/`. Their external workspace dependencies come from `foundation/` and `protocol/`. The [layer rules](../../rustd/crates/e2e/af_e2e/tests/layers.rs) allow a runner crate to link a guest crate only as a development dependency.

| Crate | Role |
|---|---|
| [`guffbolt`](../../rustd/guffbolt/GUIDE.md) | Runs the conversation, calls tools and manages child agents. You can use it in a separate Rust application. |
| [`guffbolt-ai`](../../rustd/guffbolt-ai/README.md) | Sends requests and reads replies for Chat Completions, Responses, Messages, Gemini and Ollama. |
| `af_providers` | Connects a run to the model provider, logs the calls and reports errors. |
| `afr_agent` | Gives Guffbolt the prompt, chooses the history that fits and routes tool calls. It also manages checkpoints and activity updates. |
| `afr_tools` | The tool catalog and the verbs that reach `agentsfleetd` |
| `afr_supervisor` | The stream, worker pool, heartbeats, reports, holds, clones, host stages and checkpoint transfer. It reaches every engine through `afr_engine` and names no engine crate |

Check a crate's `Cargo.toml` description for its role. Use [Rust ownership](rust-ownership.md) to locate the engine and guest communication code.

For model selection, see [routing and saved settings](models.md#routing-from-saved-settings). For missing instructions, check [the prompt](capabilities.md), [pinned memory](memory.md) and [the context window](context_lifecycle.md).

### Tool catalog

If a tool is missing, check `ExecutionPolicy.tools`. The runner offers every published tool the policy selects. If the policy names a tool the runner lacks, the runner rejects the entire run.

If the model calls a tool outside the policy, the call fails and the run continues. The daemon returns a refusal as `[kind] sentence` so the model can correct its request.

| Tool | Runs in | Notes |
|---|---|---|
| `http_request` | Supervisor, through the run's egress guard | A host's one sign-in attaches automatically (`token`, `basic`, or custom `headers`); a host with several needs `secret` to name one; cross-origin redirects never gain a sign-in |
| `web_fetch` | Supervisor or daemon | Hosts named in the run policy are read locally. A public fleet sends other HTTPS pages to Parallel Extract. |
| `notify` | Daemon, through `POST /v1/runners/me/runs/{run_id}/notifications` | Requires [account access to Pushover](../../rustd/crates/daemon/afd_fleet/src/run/notify/mod.rs) and `app-pushover` in the system workspace. The daemon checks fleet restrictions and claims the effect once per turn, independently of `http_egress`. Both keys stay on the daemon. |
| `web_search` | Daemon, through a fenced run verb | Every model uses the same function tool. A public fleet searches through Parallel Fast first, with Exa as fallback. |
| `memory_store`, `memory_recall`, `memory_list`, `memory_forget` | Supervisor | Only an explicit `core` category is pinned into later prompts |
| `request_access` | Supervisor, through a fenced run verb | A name the run already holds is answered in the runner, with no request. A new request pauses the asking turn. An existing pending request or an already approved grant lets the turn continue. |
| `ask_user` | Supervisor | Ends the run waiting on a question; a checkpoint is saved first |
| `trigger_add`, `trigger_list`, `trigger_remove` | Supervisor, through fenced run verbs | Needs a connected provider and a signing secret ([wakes on](user_flow.md#wakes-on)) |
| `task_start`, `task_input`, `task_control` | Supervisor, through task verbs | Only on a task-capable runner; automated events can also start a task |
| `propose_change` | Supervisor, inside a durable task | Validates local changes and submits them for the task's existing pull request |
| `message`, `fleet_activity` | Supervisor | Post to the current thread or read a workspace fleet's activity. |
| `fleet_steer` | Supervisor | Send work to a fleet in this workspace. Check the [receipt](runner_protocol.md#run-payload-and-fenced-verbs) before assuming another fleet received a message. |
| `schedule` | Supervisor, through runner verbs | Schedules are daemon rows, and the runner owns no timer ([schedules](data_flow.md#schedules)) |
| `update_plan` | Supervisor | Updates the current plan without starting a sandbox. |
| `define_subagent`, `invoke_subagent`, `send_message`, `manage_subagents` | Supervisor, through fenced daemon verbs | Messages require a different conversation in the same tree. Self-delivery fails before queuing a turn or cancelling a timer. Cross-turn subagents on `loops.threads`; depth cap 2, open cap 8. A child is offered its parent's tools, less the durable-task tools |
| `run_command`, `manage_process` | Sandbox | Per-process sub-cgroups `/sys/fs/cgroup/tenant/proc-<id>` with `cgroup.kill`; fast commands return inline, slow commands auto-background and push `ProcessEvent` |
| `git` | Sandbox, on a clone the supervisor made | Remote subcommands (`push`, `fetch`, `pull`, `remote`, `clone`) are refused |
| `file_read`, `file_write`, `file_edit`, `apply_patch` | Sandbox | Confined to `/workspace`; `file_edit` writes nothing when one edit fails |
| `image` | Sandbox file read, attached to the next model turn | Offered when the model's `inputs` list includes images; source size, shown size and pixel scale are capped |
| `browser_open`, `browser`, `screenshot` | Sandbox Chromium, driven by the supervisor | Requires public network egress and Chromium in the toolbox; `screenshot` requires an image-capable model |
| `tool_search` | Supervisor | Searches deferred remote MCP tool schemas on demand before calling them |

Check `[tools]` in the [configuration reference](config_reference.md#tools-web-and-mcp-servers) for tool limits.

Successful `web_search` and `web_fetch` calls save their sources with the result. The dashboard reads those sources from the saved turn. Source URLs omit credentials, query strings and fragments.

After a redirect, a local read can also cite the verified final origin. A vendor read cites the requested page.

If a long test log has a gap, the command may have produced output faster than the reader consumed it. The guest forwards output without buffering it. The host keeps up to 512 KiB at each end of unread output in memory and counts the omitted bytes.

Setting `daemon = true` suppresses stall alerts and lets the process freeze during a mid-run checkpoint. When a turn ends or a sandbox moves to another host, the runner records which daemons stopped. On resume, check `daemon_stopped_on_migrate` for processes you need to restart.

The [instructions for `trigger_add`](../../rustd/crates/runner/afr_tools/src/verbs/triggers/mod.rs) tell the model to wait for a request in the person’s latest message.
The [daemon](../../rustd/crates/daemon/afd_api_runner/src/handler/runner/trigger.rs) checks that the runner still holds the assignment. It does not interpret the message.

For `task_start` and `task_input`, the daemon also checks who sent the message.

Git hooks and aliases can run arbitrary commands. Treat access to `git` like access to `run_command`. The sandbox confines both.

When a repair targets an existing pull request, `propose_change` runs the supplied validation command in the sandbox.
The runner withholds the update if the command fails, stops early or changes the proposed files.

For example, a passing export test might rewrite a tracked fixture. Review the changed files and run validation again.
If the runner already submitted the change, [check the publication result](durable_tasks.md#publishing-to-a-pull-request) before retrying.

### Sandbox engines

`agentsfleet-runner run` defaults to Firecracker, the [only supported engine](../../rustd/crates/runner/main/src/engine.rs). If the host cannot start Firecracker, the runner exits.

Firecracker isolates each run in a microVM with its own kernel and reports `isolation` as `hardware_vm`. It supports snapshots and the `Stop` parking mode. It limits memory, processors, disk and processes, using `pids.max` in the guest's tenant control group for the process limit.

#### Engine operations

The supervisor calls the engine through three [traits in `afr_engine`](../../rustd/crates/runner/afr_engine/src/engine/mod.rs), `Engine`, `Sandbox` and `Parked`. Every method requires an implementation, so a missing method fails at compile time.

- `capabilities()` reports the engine, isolation, parking modes, snapshot support and how the engine enforces each limit.
- `grant(limits)` checks the requested limits before the build. It names any unsupported limit and never grants fewer resources than requested.
- `prepare(spec)` uses a `Uuid7` supplied by the caller. If that identifier already names a live sandbox, the engine rejects the build and identifies the sandbox.
- `Ambiguous` means the engine cannot tell whether the build succeeded. The [supervisor](../../rustd/crates/runner/afr_supervisor/src/run_loop/build.rs) cleans up that identifier once and never reuses it.
- `environment()` identifies the engine and the root filesystem. Checkpoint restore compares the toolbox's Secure Hash Algorithm 256-bit (SHA-256) digest.
- `quiesce()` checks whether any tenant processes other than daemons are still running. The runner waits for a quiet result before saving a checkpoint.
- `kill()` waits for the monitor to exit. The engine then considers the guest quiet.

On Firecracker, the guest agent checks `populated` in `cgroup.events` and reads `proc-*/cgroup.procs`. These [control groups](../../rustd/crates/guest/afg_agent/src/server/launch/tenant/mod.rs) distinguish `ephemeral` processes from `daemon` processes.

`manage_process(kill)` writes `1` to `proc-<id>/cgroup.kill` to stop the whole group, including orphaned descendants. The guest removes the group only after `populated 0` confirms that no processes remain.

#### Parking between runs

After an eligible run finishes, the supervisor [parks the sandbox](../../rustd/crates/runner/afr_supervisor/src/run_loop/park.rs) using the first mode the engine offers. If the engine offers none, the supervisor destroys the sandbox. A `Parked` sandbox runs nothing until it resumes.

- Firecracker uses `Stop`. The guest agent freezes tenant processes and syncs the disk before the monitor stops. To resume, Firecracker boots a fresh microVM on the saved disk.
- `Pause` would keep both memory and disk while suspending all processes. No engine currently offers it.

If resuming a parked sandbox fails to boot within `[sandbox] ready_timeout_seconds` (10 seconds by default), the runner starts a fresh sandbox.

#### Egress plans

The supervisor assigns each sandbox a numbered [network plan](../../rustd/crates/runner/afr_engine/src/engine/egress/mod.rs). The plan permits no network, selected destinations or the public network. Numbers increase for the lifetime of the runner process.

`afr_engine::enforce` rejects older plans, applies the new one and reads back the active plan number. `prepare` waits for that number to match before allowing commands to run. Resuming a parked sandbox requires the same check.

Firecracker verifies the allowlist by comparing the kernel's address set with the plan. To [change the plan](../../rustd/crates/runner/afr_engine_firecracker/src/engine/vm.rs) on a running microVM, it updates the virtual network interface's address set and replaces the guest's `/etc/hosts`. This gives a prestarted or resumed guest the new run's hostnames.

#### Files in and out

The sandbox cannot open host paths. The guest agent transfers files only under `/workspace` using `fs/import_stream` and `fs/export_*`. The [transfer format](../../rustd/crates/protocol/af_guest_wire/src/tree/mod.rs) limits each frame to 64 MiB.

The guest [unpacks each frame](../../rustd/crates/protocol/af_guest_wire/src/tree/stream_unpack.rs) directly into `/workspace`. The stream uses `Open`, `Entry`, `Chunk`, `Hole`, `Commit` and `Abort`. Disk usage peaks at the size of the unpacked tree because the guest keeps no archive copy.

The importer preserves sparse holes and strips set-id permission bits. On `Commit`, it applies read-only permissions to directories starting with the deepest ones. The exporter sends files as it [packs them](../../rustd/crates/protocol/af_guest_wire/src/tree/pack.rs).

A rejected path, escaping symlink, short file, altered bundle or `Abort` causes the importer to remove partial writes. With `clean_target` set, it clears the entire target directory.

The runner owns a [temporary directory](../../rustd/crates/runner/afr_supervisor/src/staging/mod.rs) for each transfer at `<storage home>/staging/<sandbox id>-<random>/`, with mode `0700`. It removes the directory after each step and empties `staging/` at startup.

- Checkout uses the run's token to fetch into the host mirror. The supervisor checks out the files into the temporary directory and imports them into the guest.
- Uploaded conversation files are fetched over HTTPS from signed links under the 20 MiB per-file limit. The runner verifies exact size and SHA-256 digest before touching disk, then places each file under `/workspace/.agentsfleet/uploads/<id>/<name>`.
- On later turns the runner checks the digest again before reusing a sandbox copy. If the guest cannot return the whole file for verification, the runner fetches the signed original again. Only current-turn uploads contribute media bytes to the new model request.
- Guest tree walks, checkpoint scans and checkpoint inventories exclude `.agentsfleet/uploads/`.
- Current-turn files whose media kind appears in the model's `inputs` list also travel directly as media parts, with pictures downscaled when needed. Every other file is read from disk using sandbox tools or converters (`pdftotext`, `pdftoppm`, `pdfinfo`, `pandoc`).
- [Checkpoint capture](checkpoints.md#when-the-runner-saves) exports the workspace into a temporary directory and reads the files there.
- Restore unpacks the checkpoint into a temporary directory and imports the files into an empty workspace.

#### The conformance suite

Enable `test-util` to use the [`afr_engine::conformance` suite](../../rustd/crates/runner/afr_engine/src/conformance/mod.rs) against `&dyn Engine`. On Linux with a usable `/dev/kvm`, [`make test-kernel`](../development.md#runner-kernel-lane-on-debian-13) runs the suite against Firecracker and then runs Firecracker-specific tests.

The suite checks resource limits, command streams, file transfers, write restrictions and behavior when `/tmp` or `/dev/shm` fills up. It tests a disconnected guest and a matrix of network decisions. Other tests look for a planted token and check shutdown, parking and snapshots.

The suite expects `Unsupported` for every feature an engine omits. For example, Firecracker supports snapshots and `Stop`, so the `Pause` test must return `Unsupported`. When comparing results, check the reported root image, tool versions, start time and parking modes.

#### Firecracker

The [`afr_engine_firecracker` engine](../../rustd/crates/runner/afr_engine_firecracker/src/lib.rs) builds one microVM per run using Firecracker's standard jailer. The jailer starts the monitor with one `--config-file` and no API socket. See [Sandbox lifecycle](#sandbox-lifecycle) for the [boot sequence](../../rustd/crates/runner/afr_engine_firecracker/src/engine/build.rs).

If startup fails with [`kvm`](../../rustd/crates/runner/afr_engine_firecracker/src/kvm.rs), check read and write access to the Kernel-based Virtual Machine (KVM) device at `/dev/kvm`. An [`nftables` failure](../../rustd/crates/runner/afr_engine_firecracker/src/engine/backend.rs) means the host cannot enforce the guest's network policy. Either failure stops the runner.

| Device | What it carries |
|---|---|
| `vda` | The toolbox: the verified loop device, read-only |
| `vdb` | The workspace: the run's ext4 image, read-write, `cache_type` `Writeback`, capped at `[sandbox] io_mib_per_second` |
| `vdc` | The plan's `/etc/hosts` and `/etc/resolv.conf`, read-only; absent under a public plan |
| `eth0` | The tap, only when the plan reaches a network |
| vsock | Guest context identifier 3; the host's end is a Unix socket in the jail |

Firecracker rounds the [memory grant](../../rustd/crates/runner/afr_engine_firecracker/src/capabilities.rs) up to whole mebibytes and the processor grant up to whole virtual CPUs. The maximum is 32 virtual CPUs.

The monitor's Linux control group (cgroup) sets `memory.high` to guest memory plus `[firecracker] monitor_overhead_mib`. The default overhead of 64 MiB comes from measurements of the monitor. The host reserves this total for each microVM.

The host also caches pending workspace writes in the same [cgroup](../../rustd/crates/runner/afr_cgroup/src/cgroup/mod.rs). Above `memory.high`, the kernel slows the monitor and writes cached pages to disk. The hard limit, `memory.max`, sits `[firecracker] write_cache_mib` higher, 256 MiB by default.

At that hard limit, the kernel can stop the monitor.

The monitor's own threads have no `pids.max` limit. The guest enforces the process limit on tenant programs.

See the [configuration reference](config_reference.md#sandboxes-and-runners) and the [`[firecracker]` settings](../../rustd/crates/runner/main/src/config/firecracker.rs) for defaults.

#### Inside a microVM

The guest kernel [starts `agentsfleet-guest`](../../rustd/crates/guest/afg_entry/src/lib.rs) as process 1. The agent [checks its process identifier and vsock device](../../rustd/crates/guest/afg_entry/src/admit.rs) before mounting filesystems. If either check fails, it reports which one and exits, protecting the host from accidental mounts.

If the guest agent dies, the microVM stops. See [checkpoint recovery](checkpoints.md#restore-on-a-replacement-runner) for the conditions that let another runner resume the work.

The guest agent mounts the file systems in [Sandbox filesystem](#sandbox-filesystem). It enables loopback so a process can reach its own `127.0.0.1` even without a network device.

The agent configures the guest kernel to allow memory allocations beyond physical capacity. If a process then uses too much memory, the kernel can stop it. Look for `out_of_memory` on the run.

The agent listens on vsock port 1024. The host sends `CONNECT 1024` through the [monitor's socket](../../rustd/crates/runner/afr_engine_firecracker/src/vsock.rs) after each boot. The client reports `Interrupted` for processes on the previous connection.

Port 1025 [passes a connection on](../../rustd/crates/guest/afg_entry/src/vm/forward.rs) to a server on the guest's own `127.0.0.1`. The host names the server's port in the first four bytes. The browser tools reach Chromium this way.

The [guest startup code](../../rustd/crates/guest/afg_entry/src/vm/linux.rs) reads `--pids-max` from the kernel command line. It applies `[sandbox] pids_max` to `pids.max` in the tenant cgroup. Every tenant process runs under that group.

If creating processes fails with `EAGAIN`, check the process limit. The guest agent runs outside the group and can still answer. At the end of the run, the supervisor [reads the `max` count](../../rustd/crates/runner/afr_supervisor/src/run_loop/park.rs) in `pids.events` through the agent.

A positive count produces `sandbox_pids_limit_hit` with `refused` and `pids_max`. Check `agentsfleet_runner_sandbox_pids_limit_hits_total` before adjusting the limit.

The guest agent runs as root and creates an [inner environment](../../rustd/crates/guest/afg_entry/src/confine/inner/mod.rs) for tenant programs. It gives them separate process, mount and inter-process communication (IPC) namespaces. The process namespace's first process cleans up orphaned children.

Each program [enters that environment](../../rustd/crates/guest/afg_entry/src/confine/inner/enter.rs) with user and group identifiers of 1000. The guest adds no further confinement. The VM isolates the tenant programs and the guest agent from the host.

Before forking, the agent [prepares the launching thread](../../rustd/crates/guest/afg_agent/src/server/launch/inner.rs) so the child starts in the tenant process namespace. During that interval, the thread cannot create another thread in the agent process. The agent restores the launching thread after the fork.

On `renew`, the guest agent destroys the inner environment, empties `/workspace` and creates a new environment without rebooting the VM. Stopping the namespace's first process ends all tenant processes. The IPC namespace disappears with the last process, including its System V objects and POSIX message queues.

#### The console

To diagnose a guest exit, search for `sandbox_console` with the matching `sandbox_id`. The `stream` and `line` fields identify the source and message. The guest kernel and agent write to the `ttyS0` serial console, which Firecracker sends to standard output.

The engine reads standard output and standard error in separate tasks so the guest can keep writing. Each task reads lines until its pipe closes. The [console reader](../../rustd/crates/runner/afr_engine_firecracker/src/console.rs) splits long lines at 64 KiB, the default Linux pipe capacity, and marks every nonfinal piece `continues`.

The [guest mounts its own `/dev`](../../rustd/crates/guest/afg_entry/src/vm/linux.rs). Only user 0 can write to `/dev/console`, `/dev/ttyS0` or `/dev/kmsg`. Tenant processes run as user 1000, so only the kernel can report events such as an out-of-memory kill on their behalf.

#### Only the host reaches the guest agent

- Before reading any bytes on either port, the guest agent checks for the host's vsock context identifier, `2`. It drops all other peers.
- The kernel disables vsock loopback, so guest processes cannot connect to their own guest agent.
- Each microVM's vsock device connects only to its own host socket. That socket belongs to the jail's user and lives inside the jail.

#### Walls between microVMs

Each microVM has its own kernel. The host also separates guests by user, storage, network and memory.

- The host assigns each [jail](../../rustd/crates/runner/afr_engine_firecracker/src/jail.rs) its own user and group starting at `[firecracker] first_jail_id`. Files use mode `0600`. One monitor cannot open another jail's image, socket or filesystem root.
- An exclusive [`flock`](../../rustd/crates/runner/afr_engine_firecracker/src/lock.rs) prevents a second monitor from attaching the same workspace image before startup.
- Each virtual network interface has its own host rules. A public plan blocks private, link-local and carrier-grade ranges, including other guests' addresses.
- Guests share the read-only toolbox drive. Each guest has a private workspace drive.
- The host disables kernel same-page merging (KSM) to keep guests' memory pages separate. The kernel tests fail if `/sys/kernel/mm/ksm/run` shows that merging is on.
- Once a run claims a prestarted microVM, that VM never returns to the pool.
- Simultaneous multithreading (SMT) stays on, so two microVMs may share a physical core. [`SECURITY.md`](../../SECURITY.md) records that risk as accepted.

#### Memory and disk admission, and the pool

If workers are free but a sandbox cannot start, look for `runner_capacity_bounded`. Its `bound_by` field identifies `memory` or `disk`. The record shows the available resources and how many guests each can support.

The host allocates physical memory as guests touch pages and disk space as they write to sparse images. This lets the engine [admit more guests](../../rustd/crates/runner/afr_engine/src/engine/bound.rs) than the host could hold if every guest used its full allowance.

After startup cleanup, the engine reads `MemAvailable` from `/proc/meminfo` and free space on the filesystem holding its state directory. It uses the lower of two limits for `sandboxes_max`.

- For memory, multiply `MemAvailable` by `[firecracker] memory_overcommit` and divide by one microVM's cgroup reservation.
- For disk, multiply free space by `[firecracker] disk_overcommit` and divide by one sandbox's disk allowance.

The [admission check](../../rustd/crates/runner/afr_engine_firecracker/src/admission.rs) rejects a build over the limit before starting a monitor. The refusal names the limiting resource. Parking with `Stop` or destroying a sandbox releases its reservation.

The runner [prestarts microVMs](../../rustd/crates/runner/afr_engine/src/warm_slots/mod.rs) using `WarmSlots` and `[firecracker] warm_pool`. Each reserves capacity, so the heartbeat subtracts the pool from the engine's `sandboxes_max`. Only runs with no network and default limits can use these slots.

For all other runs, the runner builds a sandbox when capacity permits. It advertises [credits](../../rustd/crates/runner/afr_supervisor/src/downlink/running.rs) for the smaller of `worker_count` and the remaining sandbox capacity.

If guests exhaust host memory, the host kernel can stop a monitor. The engine logs `sandbox_lost` and returns `lost` for every call to that sandbox. Its run ends with a transport failure while the other sandboxes continue.

#### Sizes

All sandboxes use the runner's `[sandbox]` settings. Run assignments carry no size overrides, and sandboxes have no swap. Check the [configuration reference](config_reference.md#sandboxes-and-runners) for memory, processor, process, disk and disk-speed defaults.

### Sandbox filesystem

The guest agent mounts a fixed set of file systems before it serves the host ([guest mounts](../../rustd/crates/guest/afg_entry/src/vm/linux.rs)). The drives behind them are listed under [Firecracker](#firecracker).

| Inside | From | Mode |
|---|---|---|
| `/usr`, `/etc` | The toolbox drive, `vda`, mounted at `/toolbox` and bound in place | Read-only |
| `/proc`, `/sys`, `/dev`, `/dev/pts` | The guest kernel's own | As the guest mounts them |
| `/dev/shm` | A private in-memory filesystem, a quarter of the run's memory | Read-write |
| `/tmp`, `/workspace` | Directories on the workspace drive, `vdb` | Read-write |
| `/run` | A private in-memory filesystem, mode `0755`: only the guest agent writes there (its hosts and resolver files) | Read-only for tenants |
| `/etc/hosts`, `/etc/resolv.conf` | The names drive, `vdc`, under `deny_all_egress` and `allow_list_egress`; the toolbox's own under `allow_all` | Read-only |

The guest sees host files only through its drives. Inside the guest, filesystem permissions let tenant processes write to `/workspace`, `/tmp` and `/dev/shm`. Writes to the toolbox and `/run` fail.

### Network egress

If a package install or test cannot reach a service, check the runner's network policy first.

| Policy | What a sandbox can reach |
|---|---|
| `allow_all` | Every public IPv4 address through the microVM's tap, with reserved ranges dropped |
| `deny_all_egress` | Nothing; the microVM gets no network device. A missing assignment gets this too |
| `allow_list_egress` | Only the run's allowlist, through one virtual ethernet pair `afv<slot>` on `10.69.<slot>.0/30` |

For `allow_list_egress`, the runner uses netlink to create an nf_tables table named `inet afegress<slot>` on the host. The forwarding rules block port 53, allow the listed IPv4 addresses and drop all other traffic.

Each microVM reaches its host link through [`tap0`](../../rustd/crates/runner/afr_firewall/src/egress/guest.rs), a virtual network interface in a separate network namespace. It uses `172.16.0.0/30` and has no IPv6 support.

The namespace's table only translates addresses. The host decides which traffic to allow and applies each table only to its own link. A guest cannot clear those rules or change another sandbox's traffic.

The allowlist uses the runner's `registry_allowlist`, or the default package registries when that list is empty.

The supervisor resolves those names to IPv4 and writes them into the sandbox's `/etc/hosts`. Its `/etc/resolv.conf` names no server, so a sandbox cannot tunnel data through Domain Name System (DNS) lookups.

If startup fails, check for a hostname that has no IPv4 address or a failure to create the rules through netlink. The runner also rejects a secret's host if it resolves to a private or reserved address.

At startup the runner creates and removes a test table. If that check fails, the runner exits with `nftables` before starting any sandbox. After a successful check, it takes the [host's network lock](../../rustd/crates/runner/afr_firewall/src/egress/lock.rs) before removing tables left by a crash.

The lock prevents a second runner from deleting another runner's tables.

Within the runner's policy, two fleet settings control HTTP tools (`http_egress` and `package_domains`). New fleets start with **Public internet** on (`http_egress = public`, `package_domains = false`). Changing them needs `fleet:write`.

When `http_egress` is `restricted`, the runner blocks outbound HTTP tools unless a person enables **Packages** (`package_domains`) to allow package registries.

**Public internet** sets `http_egress` to `public` and permits public HTTPS hosts within the runner policy. Both modes reject plain HTTP and block local reads to private, loopback and link-local addresses. The runner repeats the checks at each redirect.

Network egress does not relax credential host binding. Each minted app token (`ExecutionPolicy.mintable[].allowed_hosts`) carries canonical API destination hosts from the daemon's app registry. An empty `allowed_hosts` list fails closed, so a prompt-injected fleet with **Public internet** on cannot send a minted token to an arbitrary host.

Static secrets go only to their own `host`. The daemon reads its search and extraction credentials from `PLATFORM_ADMIN_WORKSPACE_ID`.

For a GitHub run with write access, look for `agentsfleet-repair/<base64 of the turn ID>` in `RepositoryBinding.repair_branch`. The prompt reads this field directly for `## Trusted repair context` without special HTTP origin rules. GitHub API calls still follow `http_egress` and `package_domains`.

By default, `http_request` follows up to 20 [redirects](../../rustd/crates/harness/af_egress/src/redirect/mod.rs) only for a GET without a body. A cross-origin redirect strips supplied headers and disables sign-in attachment for the remaining chain. An untrusted host therefore cannot redirect a fleet onto a signed-in host to attach credentials.

### Model calls

`af_providers` opens each model turn through `guffbolt_ai::wire::Connected`. Rig streams the reply as a `StreamTurn`. `HttpTransport` uses the runner's [pooled client](../../rustd/crates/harness/af_providers/src/transport/mod.rs), which rejects private or reserved destinations without retrying.

A reply must fit in one runner frame to reach the daemon. For timeouts, check the `[inference]` settings for connection time and silence between bytes in the [configuration reference](config_reference.md#chat-and-models).

Dropping the turn cancels it, including when the caller's deadline expires.
A provider that sends no bytes for `stream_idle_timeout_seconds` also ends the turn.
The runner skips retries in either case.

To avoid duplicate charges or text, the runner retries only before it knows the cost or displays any text.

If a provider omits usage, the runner reads the raw response again for token counts only. A failed answer still counts as a failure.

### Credentials

The run carries model keys and references to approved fleet secrets. The supervisor keeps these in memory and writes none to disk.

To [fetch a repository](../../rustd/crates/runner/afr_supervisor/src/workspace_clone/mod.rs), the supervisor sends a one-hour token for that repository in an in-memory header. The clone configuration contains only the plain URL. The supervisor sends the [checkout](../../rustd/crates/runner/afr_supervisor/src/run_loop/checkout.rs) from a temporary host directory through `import`, keeping the token outside the sandbox.

The supervisor mints a connected app's bearer token on first call to an `allowed_hosts` entry via `POST /v1/runners/me/credentials/mint`. It attaches static `custom_secret` sign-ins by canonical host (`{token}`, `{username, password}`, or `{headers}`). The daemon checks the fleet's current grants.

The network guard refuses caller headers colliding with a sign-in (`credential_header_conflict`). It masks minted tokens, stored secret fields, custom header values, and derived Basic auth strings in responses.

Revoking a grant blocks the next run and the next token request from using that grant. A live run keeps any token it already received.

`message` and `schedule` mask minted tokens before text leaves the runner. The daemon then masks the fleet's static secrets before posting to Slack or storing a schedule.

### Workspace between runs

A chat run that ends as [`processed` or `sleeping`](../../rustd/crates/runner/afr_supervisor/src/report/mod.rs) can leave a [parked sandbox](../../rustd/crates/runner/afr_supervisor/src/parks/mod.rs). To find out why a later run started fresh, compare the fleet, workspace, limits, network policy and repository binding.

All five must match. If the next run resumes before the parking deadline, it can use the files the previous run left.

```text
eligible chat ends ──► park ──► parked (≤ 10 min, ≤ 1 per worker)
                                      │
   next run, same fleet and key ──────┼──► resume ──► new guest, saved disk
   other key or a failed resume ──────┼──► destroy ──► fresh sandbox
   deadline · worker needed ·         │
   shutdown · refused report ·        └──► destroy
   fleet archived, deleted or parked elsewhere
```

Every command session ends with the run, so processes cannot survive parking. The host never writes to a parked clone because a tenant could change `.git` to redirect a privileged write.

[Durable tasks and subagents](../../rustd/crates/runner/afr_supervisor/src/run_loop/park.rs) never park their sandboxes.
A durable task restores its own checkpoint into a fresh workspace.

A turn that moves to another runner also relies on a [checkpoint](checkpoints.md) for its files. See [runner fleet](runner_fleet.md#capacity-and-parked-sandboxes) for the daemon's rules for reusing sandboxes.

### Toolbox

If a test passes locally but reports a missing command in the sandbox, check the [toolbox manifest](../../scripts/toolbox/manifest.txt). The Debian image includes Git, Python 3, ripgrep, jq, curl, poppler-utils, uv, Bun, pandoc, and Chromium Headless Shell. Each package uses the latest version in its pinned Debian snapshot.

Bun provides `bun`, `bunx` and `node`. The `node` command runs scripts and supports `node -p process.version` but cannot answer `node --version`. The toolbox omits Node.js, system package managers, Perl, Go and C compilers.

`make toolbox-image` uses mmdebstrap and the manifest's Debian snapshots to build the toolbox. It produces an Enhanced Read-Only File System (EROFS) image with LZ4HC compression.

Two builds from the same release record must match byte for byte. The amd64 build rejects images above 500,000,000 bytes. The kernel test `test_toolbox_image_fits_its_size_cap` checks the same limit.

The Continuous Integration (CI) host scans the image with Syft and Grype. Any fixable Critical finding blocks signing. Cosign signs the release manifest, and the runner verifies that signature offline.

The host downloads the image at installation and keeps the current and previous versions. Each run holds its own reference to the image it uses.

Before reporting ready, the host verifies the manifest and opens the image once without following links. It hashes and mounts that same open file read-only, so replacing the path cannot change the mounted image. Firecracker uses the verified mount's loop device directly.

### Sandbox lifecycle

```text
run start
  ├─ admit      reserve a slot or report the limiting resource (memory or disk)
  ├─ mkdir <state>/<sandbox id>         mode 0700, never reused
  ├─ workspace.img 4 GiB → ext4, owned by the guest user, never host-mounted
  ├─ jail user · image lock · netns, tap and host table · chroot · cgroup leaf
  ├─ jailer → firecracker --config-file --no-api
  └─ ready once the agent answers over vsock and the plan reads back in force
            … the turn runs …
  eligible chat: freeze tenant → sync disk → stop monitor → keep disk
  release: monitor → cgroup → host table and pair → namespace → chroot → lock, jail user
  destroy: release, then the directory and its image
```

At startup the engine removes run directories, network tables and virtual links left by a crashed runner. During a build, the supervisor allows 10 seconds for the guest agent to answer before declaring the sandbox unavailable.

Check `RUNNER_STORAGE_HOME` for the storage directory, which defaults to `/var/lib/agentsfleet-runner`. It holds toolbox images, per-run sandboxes, `staging/` and one Git mirror per workspace and repository.

For a slow startup, compare `egress_ms`, `prepare_ms` and `checkout_ms` in `run_completed`. The `sandbox_wait_ms` field shows how long a tool waited for the build.

For trends across runs, look up `agentsfleet_runner_sandbox_*` in [the runner census](../../rustd/crates/runner/afr_telemetry/src/families/census.tsv). These metrics cover startup, wait and release times, build outcomes, parking and process limits.

### What a fleet delete leaves

Deleting a fleet stops live runs and [purges the fleet's rows](data_flow.md). Other records follow separate retention rules.

| Copy | What happens |
|---|---|
| Usage lines | Kept; they name the run, never its content |
| A live run on a runner | Stops at the Cancel or its next host heartbeat, which carries the cancellation |
| Logs, traces and metrics | Never hold prompts, answers or secret values |
| Provider requests | Follow the provider's retention; a local stop cannot erase them upstream |
| Database backups | Follow the infrastructure's backup retention |

### Generated files

A completed chat can [prepare files for download](../designs/workspace-file-delivery.md) before releasing the guest.
The runner reads one mebibyte at a time and records the manifest in its completion report.
A separate worker transfers the sealed files after settlement and resumes from the last acknowledged offset after restart.

The runner uses its configured file concurrency and retries each transfer independently.
Delivery does not alter the answer outcome.

Each transfer uses `POST /v1/runners/me/runs/{run_id}/artifacts` with the current fence.
The daemon reuses the checkpoint storage client and purge queue. A generated file occupies one private object, separate from checkpoint data and from uploads loaded into later guests. Files over 8 MiB use native multipart upload.


### Browser access

If `browser_open` and `browser` are missing, check that the fleet and the runner both allow public access.
The toolbox must include Chromium and its renderer sandbox helper.
Models that accept images can also [request screenshots](../../rustd/crates/runner/afr_agent/src/offer/mod.rs).

The runner [starts one browser](../../rustd/crates/runner/afr_supervisor/src/browser/mod.rs) on demand and keeps its profile in guest memory.
Before the final checkpoint, the runner confirms that the browser stopped and removes its profile.
The conversation retains tool activity and sources for successful page reads.

The browser [checks each intercepted request](../../rustd/crates/runner/afr_supervisor/src/browser/session/network.rs) against the run's network policy.
It adds approved names to the guest's read-only hosts map.
[Firecracker's network rules](../../rustd/crates/runner/afr_supervisor/src/egress/mod.rs) block reserved addresses and match allowed destinations by IP address.

## Limits

- `scripts/toolbox/guest.sh` rejects guest kernels with vsock loopback enabled.
- A prestarted microVM accepts only runs with no network and default limits.
- No engine offers `Pause`, so resuming a parked sandbox always boots a new guest on the saved disk.
- The sandbox refuses `git push`. A durable task's `propose_change` can update an existing pull request. It cannot create or merge one.
- The default registries share IP addresses with other sites. For strict isolation, use a registry mirror the operator controls.

## Related pages

- [Runner fleet](runner_fleet.md): registration, policy, tiers and failure recovery
- [Runner protocol](runner_protocol.md): the stream, heartbeats and report delivery
- [Checkpoints](checkpoints.md): what a replacement runner restores
- [Access](user_flow.md#access): where a grant and its secret hosts come from
- [Configuration reference](config_reference.md): runner keys such as `[sandbox]`, `[tools]` and `[firecracker]`
- [Observability](observability.md): runner metrics and logs
