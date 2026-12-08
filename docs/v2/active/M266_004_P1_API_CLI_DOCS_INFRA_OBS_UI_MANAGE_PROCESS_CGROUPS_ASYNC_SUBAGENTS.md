<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M266_004: Background manage_process, sub-cgroup kill, and async subagents

**Prototype:** v2.0.0

**Milestone:** M266

**Workstream:** 004

**Date:** Dec 07, 2026

**Status:** IN_PROGRESS

**Priority:** P1, delivers event-driven background shell processes, orphan-free cgroup teardown, parallel read-only tool calls, and cross-turn isolated async subagents with zero-token parent sleep

**Categories:** API, CLI, DOCS, INFRA, OBS, UI

**Batch:** B3, runs after M266_001, M266_002, and M266_003 land

**Depends on:** M266_001 (PostgreSQL timers and early-cancel), M266_002 (`exec.lanes` with `parent_lane_id`, `workspace_mode`, `Down::InboxReady`, and `TenantTranche`), and M266_003 (host Non-Volatile Memory Express (NVMe) bare mirror for fast `share`/`branch` subagent checkouts)

**Provenance:** Large Language Model (LLM) drafted (gemini-3-pro, Dec 07, 2026), grounded in the event-driven runtime audit against `main` (`9b5221cd4`), updated on open with Indy's approved Dec 08, 2026 `manage_process` / `process_id` / `ProcessEvent` rename

**Canonical architecture:** `docs/architecture/runner_execution.md`, `docs/architecture/thread_model.md`, `docs/architecture/run_flow.md`, `docs/architecture/web_app.md`, `docs/architecture/config_reference.md`

---

## Overview

**Goal (testable):** Agents run auto-backgrounding shell commands with `manage_process` and sub-cgroup kill, run read-only tools in parallel, and spawn isolated cross-turn async subagents with zero-token parent sleep.

**Problem:** Source inspection across `guffbolt`, `afg_agent`, `afg_entry`, and `afr_agent` shows four synchronous and isolation limits:
1. Command tools split awkwardly between `shell` (hard-kills at timeout) and `exec_command` (forces repeated `write_stdin("")` LLM polling turns). Neither offers `list`, `status`, `send_input`, `kill`, or reactive `ProcessEvent` push notifications.
2. `afg_agent` kills only the leader's process group (`pgid`). Double-forked or `setsid` grandchildren survive inside `/sys/fs/cgroup/tenant`, causing `prove_quiescent` to return `Quiescence::Busy` and block durable tasks.
3. Multi-tool steps run serially (`guffbolt/src/drive/call.rs`), and `DurableTask::after_group` calls the decision model (plus a 30-second summary on overflow) after every tool step instead of at yield, answer, or slice boundaries.
4. Subagents run only as in-process `FuturesUnordered` sharing one `/workspace`: sibling coders clobber files, live children trigger `RecoverySkip::BusyChildren`, `Child.inbox` is missing from `Census`, `send_input` queues without waking idle children, child `Ending::Waiting` fails with `ErrorCode::QUESTION_PENDING`, and parent turn end kills all children.

**Solution summary:** First, upgrade `afg_entry`, `af_cgroup`, and `afg_agent` to isolate each process inside `/sys/fs/cgroup/tenant/proc-<id>` with `cgroup.kill` teardown and non-recursive quiescence tracking, unifying `run_command` + `manage_process` + reactive `ProcessEvent` push (§1). Second, add zero-token `EventWait`, bounded parallel read-only tool calls, and boundary-only `DurableTask` decision checks (§2). Third, promote cross-turn async subagents onto `M266_002`'s `exec.lanes` with `define_subagent`, `invoke_subagent`, `send_message`, `manage_subagents`, privilege intersection, `[tools] max_open_subagents = 8`, and shared wallet/task billing (§3). Fourth, render background processes and subagents in Command-Line Interface (CLI) and Web App views (§4), then verify end to end with a 20-case tool-behaviour evaluation (§5).

**Design flow:** Calling `run_command(wait_ms_before_async, notification_timeout_ms, daemon)` places the process inside `/sys/fs/cgroup/tenant/proc-<id>`. Exiting within `wait_ms_before_async` returns inline output; otherwise it returns `process_id` and streams `ProcessEvent::StillRunning` / `ProcessEvent::Exited` over Virtual Socket (vsock) (with `output_tail` buffered in host `afr_guest_client` / `Sessions` up to 512 KiB `EDGE_BYTES`, keeping guest Random-Access Memory (RAM) unbuffered). Calling `invoke_subagent(type_name, role, prompt, model?, workspace?)` validates parent `fencing_token`, privilege bounds, `max_subagent_depth = 2`, and `max_concurrent_subagents = 8`, opens a child `exec.lanes` row in `inherit`, `share`, or `branch` mode, and returns `conversation_id` immediately so the parent sleeps at zero tokens until the child inserts a fenced `subagent_msg` into the parent's `exec.inbox` (cancelling matching `M266_001` timers atomically).

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(runtime): add manage_process, sub-cgroup kill, and cross-turn async subagents
- **Intent (one sentence):** Agents run background builds and isolated cross-turn subagents without polling loops, orphan cgroup blocks, or file clobbering while idle parents and subagents sleep at zero tokens.
- **Authoring handshake:** Indy approved unified auto-backgrounding `run_command` + `manage_process` (renamed from `manage_task` on Dec 08, 2026 so shell process controls never collide with `fleet.durable_tasks`), per-process sub-cgroup teardown, parallel read-only tools, and cross-turn async subagents (`define_subagent`, `invoke_subagent`, `send_message`, `manage_subagents`, `inherit`/`share`/`branch`) as Workstream `M266_004`. ASSUMPTIONS I'M MAKING: 1. `guffbolt` stays standalone and publishable (`cargo publish -p guffbolt-ai -p guffbolt --dry-run` passes); daemon-backed subagents and `EventWait` plug in via `guffbolt` traits (`SubagentBackend`, `EventWaitSource`), while `guffbolt`'s standalone in-process `Agents` keeps its own `Census` `Child.inbox` fix for external library consumers. 2. Because Firecracker implements `ParkMode::Stop` only (`runner_execution.md`), `daemon = true` processes survive in-run `EventWait` sleeps and mid-run boundary checkpoints, while any turn-end stop or host migration stops guest processes and emits a `daemon_stopped_on_migrate` notice on resume. 3. CLI `fleet steer` (Server-Sent Events (SSE)) and `fleet logs` (Representational State Transfer (REST)) plus Web App activity views render subagent and process frames cleanly while hiding internal cgroup paths.
- **Implementer handshake:** recorded in the Pull Request (PR) Session Notes at PLAN, before any edit (`SPEC-HANDSHAKE`).

## Implementing agent — read these first

1. `rustd/crates/guest/afg_entry/src/vm/linux.rs`: Linux cgroup v2 `/sys/fs/cgroup/tenant` setup and `fsuid=1000` privilege drop.
2. `rustd/crates/guest/afg_agent/src/server/process/mod.rs`: guest process launcher upgraded to per-process sub-cgroups and `cgroup.kill`.
3. `rustd/guffbolt/src/drive/mod.rs`: main step loop extended with `EventWait` and parallel read-only calls.
4. `rustd/crates/runner/afr_agent/src/loop/durable_task.rs`: `after_group` decision boundary and `max_model_nanos` enforcement.
5. `rustd/crates/daemon/afd_gate/src/policy/catalog.rs`: published tool policy catalog enforced on runner start.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M266_004_P1_API_CLI_DOCS_INFRA_OBS_UI_MANAGE_PROCESS_CGROUPS_ASYNC_SUBAGENTS.md` | EDIT, then close into Notion (`workflow.memory`) | this spec |
| `rustd/crates/daemon/afd_db/src/migration.rs` | EDIT | register `20261207140000_exec_subagent_roles.sql` (`MIG`) |
| `rustd/crates/daemon/afd_db/schema/20261207140000_exec_subagent_roles.sql` | CREATE | single-table slot persisting `define_subagent` roles scoped to `root_lane_id` |
| `rustd/crates/foundation/af_core/src/error_code/request.rs` | EDIT | register `UZ-SUBAGENT-*` codes (depth/fan-out cap, duplicate role, privilege escalation) |
| `rustd/crates/foundation/af_core/src/error_code/problem/` | EDIT | match `UZ-SUBAGENT-*` problem entries (`CODE-ERRREG`) |
| `rustd/crates/foundation/af_cgroup/src/` | EDIT | support sub-cgroup create, `cgroup.kill`, `populated 0` wait + `rmdir`, and recursive quiescence check |
| `rustd/crates/foundation/af_observability/src/metrics/census.tsv` | EDIT | declare subagent invocation, background process, and subagent message counters |
| `rustd/crates/foundation/af_observability/src/metrics/declared/` | EDIT | register new counters matching `census.tsv` |
| `rustd/crates/protocol/af_guest_wire/src/protocol/` | EDIT | add `process/list`, `process/status`, and `daemon` sub-cgroup fields |
| `rustd/crates/protocol/af_wire/src/paths.rs` | EDIT | add fenced runner subagent/role routes and tenant subagent list route |
| `rustd/crates/protocol/af_wire/src/subagent_verb/` | CREATE | request/response wire types with `u64` `fencing_token`, `operation_id`, and `garde` bounds |
| `rustd/crates/guest/afg_entry/src/vm/linux.rs` | EDIT | enable `+memory +pids` on `tenant/cgroup.subtree_control` and wrap root cgroup ops via `FilesAs::root` for `fsuid=1000` |
| `rustd/crates/guest/afg_entry/src/track/held.rs` | EDIT | collect held PIDs across `tenant/cgroup.procs` and all `proc-*/cgroup.procs` child cgroups |
| `rustd/crates/guest/afg_entry/src/vm/tracker.rs` | EDIT | track non-recursive `cgroup.events` (`populated`) across `ephemeral` vs `daemon` sub-cgroups |
| `rustd/crates/guest/afg_agent/src/server/process/` | EDIT | spawn each command inside `/sys/fs/cgroup/tenant/proc-<id>`, kill via `cgroup.kill`, `rmdir` on exit, expose `list`/`status` |
| `rustd/crates/guest/afg_agent/src/server/launch/tenant/mod.rs` | EDIT | update `Tenant::idle()` for non-recursive sub-cgroup quiescence |
| `rustd/crates/runner/afr_guest_client/src/client/` | EDIT | expose `process/list`/`status`, keep bounded 512 KiB `EDGE_BYTES` tail in host RAM, push `ProcessEvent` immediately |
| `rustd/guffbolt/src/tools/process/` | EDIT | unify `run_command` (`wait_ms_before_async`, `notification_timeout_ms`, `daemon`, `tty`, `max_output_tokens`) and `manage_process`; retire `shell`/`exec_command`/`write_stdin` |
| `rustd/guffbolt/src/tools/env/mod.rs` | EDIT | update `Env` / `LocalEnv` for unified `run_command` and `manage_process` |
| `rustd/guffbolt/src/tools/builder/catalog.rs` | EDIT | expose new tool catalog and per-call `is_read_only_parallel(&Call) -> bool` |
| `rustd/guffbolt/src/drive/mod.rs` | EDIT | add zero-token `EventWait` loop arm over `EventWaitSource` trait |
| `rustd/guffbolt/src/drive/call.rs` | EDIT | run contiguous read-only tool calls in parallel (bounded at 8) preserving `step.calls` order |
| `rustd/guffbolt/src/agents/` | EDIT | serialize `Child.inbox` in standalone `Census`; add `SubagentBackend` trait for `define`/`invoke`/`send_message`/`manage_subagents` |
| `rustd/guffbolt/src/tools/agents/` | EDIT | wire new async subagent tools and prompt guidance |
| `rustd/guffbolt/GUIDE.md` | EDIT | update standalone `guffbolt` tool and trait documentation |
| `rustd/guffbolt/tests/fixtures/event_driven_eval_cases.json` | CREATE | 20-case golden evaluation set for grounding and zero-polling behaviour (R6) |
| `rustd/crates/daemon/afd_gate/src/policy/catalog.rs` | EDIT | replace `shell`/`exec_command`/`write_stdin` and legacy `SUB_AGENTS` with `run_command`, `manage_process`, and async subagent tools |
| `rustd/crates/runner/afr_tools/src/` | EDIT | bind `run_command`, `manage_process`, and `SubagentBackend` to runner HTTP verbs |
| `rustd/crates/runner/afr_agent/src/engine/boundary.rs` | EDIT | remove `RecoverySkip::BusyChildren` (independent daemon subagent lanes) |
| `rustd/crates/runner/afr_agent/src/loop/` | EDIT | bump default `CAPS.open` from 6 to 8, allow `daemon` sessions during boundary checkpoint freeze, record `daemon_stopped_on_migrate`, move decision call to boundary while checking `max_model_nanos` every step |
| `rustd/crates/runner/afr_agent/tests/golden/offered_tools.json` | EDIT | update golden offered tool schemas |
| `rustd/crates/runner/afr_supervisor/src/run_loop/` | EDIT | set up `inherit`/`share`/`branch` microVMs from host NVMe mirror and runner-mediated `share` checkpoint merge |
| `rustd/crates/daemon/afd_fleet/src/subagent/` | CREATE | `define.rs`, `spawn.rs`, `message.rs`, `kill.rs` (recursive Common Table Expression (CTE)), `rollup.rs` |
| `rustd/crates/daemon/afd_http/src/route/runner.rs` | EDIT | mount runner subagent role, invoke, message, list, and kill routes |
| `rustd/crates/daemon/afd_http/src/route/fleet.rs` | EDIT | mount `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/subagents` |
| `rustd/crates/daemon/afd_api/tests/route_inventory.rs` | EDIT | add new subagent routes to `INVENTORY` |
| `rustd/crates/daemon/afd_api/tests/route_meta_total.rs` | EDIT | update route counts (`LOCAL.md`) |
| `rustd/crates/daemon/afd_api_wire/src/tail/` | EDIT | add `subagent_spawned`, `subagent_messaged`, `subagent_settled`, `process_started`, `process_exited` tail frames (carrying `turn_id`) |
| `rustd/crates/daemon/afd_api_runner/src/` | EDIT | handlers for fenced runner subagent verbs (`garde` bounds, `operation_id` idempotency) |
| `rustd/crates/daemon/afd_api_tenant/src/` | EDIT | handler for tenant `GET .../subagents` and SSE frames |
| `rustd/crates/e2e/af_e2e/tests/` | EDIT | update `integration_rust_runner_nested.rs` and add `integration_e2e_manage_process_and_async_subagent_orchestration` |
| `public/openapi.json` | EDIT | regenerate via `agentsfleetd --no-banner openapi` |
| `cli/src/commands/fleet/` | EDIT | render subagent and process frames in `steer` (SSE) and `logs` (REST) at 100% coverage |
| `cli/test/` | EDIT | unit/in-process/subprocess tests for new frames (100% function + line coverage) |
| `ui/packages/app/lib/api/turns-types.ts` | EDIT | add new `FRAME_KIND` variants |
| `ui/packages/app/lib/api/turns.ts` | EDIT | decode new `LiveFrame` payloads |
| `ui/packages/app/app/live/` | EDIT | proxy `GET .../subagents` route |
| `ui/packages/app/lib/streaming/` | EDIT | fold subagent and background-process frames idempotently across backfill (100% coverage) |
| `ui/packages/app/components/domain/activity/` | EDIT | render subagent lifecycle and background process status cards (100% coverage) |
| `docs/architecture/runner_execution.md` | EDIT | document sub-cgroups, `run_command`/`manage_process`, and `daemon_stopped_on_migrate` |
| `docs/architecture/thread_model.md` | EDIT | document cross-turn subagent lanes, privilege intersection, and `share` handback |
| `docs/architecture/run_flow.md` | EDIT | document `EventWait`, parallel read-only calls, and boundary decision checks |
| `docs/architecture/web_app.md` | EDIT | document subagent and background process activity frames |
| `docs/architecture/config_reference.md` | EDIT | update `[tools] max_open_subagents` default from 6 to 8 |

Post-merge follow-up outside this repository (`.orly/LOCAL.md`): open a matching branch in `~/Projects/docs` to document `manage_process` and async subagent tools in `fleets/tools.mdx` and the changelog.

## Applicable Rules

- **`code.md`** — `FLL` (file ≤350 lines, function ≤50, method ≤70), `NLG` (replace `shell`/`exec_command`/`write_stdin` and legacy runner `SUB_AGENTS` in place), `GRD`, `ORP`, `CODE-MSID`.
- **`languages/rust.md`** — `ERR-RS`, `RS-UNWRAP`, `RS-COMBOS`, `RS-RACE`, standalone `guffbolt` publish check.
- **`languages/typescript.md`** — 100% CLI and Web App coverage floors, `ast-grep` rules (`app-api-template`, `cli-env-read`).
- **`domains/http.md` & `domains/http-responses.md`** — `HTTP-ROUTE`, `HTTP-GARDE`, `HTTP-FIELD` (`daemon`, no `is_` wire prefix), `HTTP-DURATION` (integer ms), Request for Comments (RFC) 7807 `UZ-*` codes.
- **`domains/sql.md`** — `MIG`, `SQL-SLOT`, `SQL-TIMECOL`, `TXN`, `SGR`.
- **`tests.md`** — `TCF`, `TST-NAM`, `TEST-LANE` (`integration_*` naming), `TEST-NEG`, `TEST-RACE`, `TEST-SKIP`, `STR`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` (`clippy -D warnings`, `guffbolt standalone`, `ast-grep`, CLI/app lint) | yes — `guffbolt`, guest, runner, daemon, CLI, Web App, and docs change | keep daemon types behind `guffbolt` traits; pass `cargo publish -p guffbolt-ai -p guffbolt --dry-run` |
| `make test-unit`, `make test-integration`, `make test-coverage-kernel` | yes — Linux cgroups need kernel lane as user 0; CLI/app need 100% coverage | assert user 0 in kernel tests (`TEST-SKIP`); name all datastore tests `integration_*` |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes — `guffbolt`, `afr_agent`, `afd_fleet`, UI streaming | split `afd_fleet/src/subagent/` into `define.rs`, `spawn.rs`, `message.rs`, `kill.rs`, `rollup.rs` |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/guest/afg_agent/src/server/launch/tenant/freezing.rs` and `rustd/crates/foundation/af_cgroup/src/freezer/mod.rs` (Linux cgroup v2 freezer interface) plus `rustd/crates/daemon/afd_approval/src/inbox/resolve/mod.rs` (durable wakeup turning a waiting lane ready upon external reply). CLI updates follow all six `SPEC-PRIOR` practices: command/handler/error separation, handlers neither print nor exit, single rendering layer, structured JSON errors, three test tiers at 100% coverage, and JSON default on non-terminal (non-TTY) stdout.

## Sections (implementation slices)

### §1 — Guest per-process sub-cgroups (`cgroup.kill`), `run_command`, `manage_process`, and `ProcessEvent`

In `afg_entry/src/vm/linux.rs`, enable `+memory +pids` on `/sys/fs/cgroup/tenant/cgroup.subtree_control` and wrap root sub-cgroup operations (`mkdir`, `cgroup.kill`, `rmdir` after `populated 0`) via `FilesAs::root(GUEST_USER, ...)` so `/sys/fs/cgroup/tenant` stays root-owned while `afg_agent` (running as `fsuid=1000`) isolates every spawned command inside `/sys/fs/cgroup/tenant/proc-<id>` tagged `ephemeral` or `daemon`. Because cgroup v2 `cgroup.procs` is non-recursive, update `Tenant::idle()`, `afg_entry/src/track/held.rs`, and `afg_entry/src/vm/tracker.rs` to inspect `cgroup.events` (`populated`) and `proc-*/cgroup.procs` across sub-cgroups, and update `Sessions::is_quiescent()` + `recovery_boundary.rs` so `daemon` sub-cgroups freeze cleanly during mid-run boundary checkpoints without triggering `RecoverySkip::BusySessions`.

Because Firecracker implements `ParkMode::Stop` only, `daemon` processes survive in-run `EventWait` sleeps and mid-run checkpoints, while turn-end stop or host migration records running daemon commands in checkpoint metadata and emits `daemon_stopped_on_migrate` on next resume. Add `process/list` and `process/status` to `af_guest_wire` and `afg_agent` (keeping the bounded 512 KiB `EDGE_BYTES` output tail in host `afr_guest_client` / `Sessions` rather than guest RAM). Unify `run_command` (`command_line`, `cwd?`, `wait_ms_before_async?`, `notification_timeout_ms?`, `daemon?`, `tty?`, `max_output_tokens?`) and `manage_process` (`action: list | status | send_input | kill`, `process_id?`, `input?`) in `guffbolt`, `afr_tools`, and `afd_gate`, streaming `ProcessEvent::StillRunning` (suppressed when `daemon = true`) and `ProcessEvent::Exited` directly from vsock.

- **Dimension 1.1** — `manage_process(kill)` kills double-forked `setsid` grandchildren via `cgroup.kill`, removes `proc-<id>`, and allows `prove_quiescent` to return `Ok(())` (`Quiescence::Quiet`) → Test `test_sub_cgroup_kill_eliminates_setsid_orphans_and_allows_quiesce` (unit, Linux kernel lane as user 0): spawn `setsid sleep 300 &` as `fsuid=1000`, call `manage_process(kill)` → `proc-<id>` drains to `populated 0` and `rmdir`s, `sleep` Process Identifier (PID) is dead, and `prove_quiescent` returns `Ok(())`. False pass rejected: killing only leader `pgid` or skipping without user 0 (`TEST-SKIP`).
- **Dimension 1.2** — fast command returns inline; slow command auto-backgrounds and pushes `StillRunning` then `Exited`; `daemon = true` suppresses stall alerts and emits `daemon_stopped_on_migrate` after stop/migrate → Test `test_command_auto_backgrounds_events_and_daemon_migrate_notice` (unit, `guffbolt` + `afr_agent`): run 50ms command (`wait_ms_before_async = 500`) → inline output; run 300ms silent command (`wait_ms_before_async = 50`, `notification_timeout_ms = 100`) → returns `process_id`, emits `StillRunning`, then `Exited` with exit code and tail; run `daemon = true` across boundary checkpoint (survives without `BusySessions`) and across turn-end stop/resume → resume injects `daemon_stopped_on_migrate`. False pass rejected: requiring `write_stdin("")` polling or omitting `daemon_stopped_on_migrate`.
- **Dimension 1.3** — `manage_process` refuses unknown `process_id`, missing `input`, or writes to exited processes cleanly → Test `test_manage_process_rejects_unknown_id_and_exited_stdin` (unit, `guffbolt`): call `status`, `send_input`, and `kill` on missing/exited IDs → structured tool error with zero panics and `exit_kind = "killed"` metric verified. False pass rejected: swallowing missing IDs silently.

### §2 — Reactive `EventWait`, parallel read-only tool calls, and boundary decision evaluation

Add a zero-token `EventWait` loop arm to `guffbolt::drive` over `EventWaitSource`: when the model emits no tool calls while non-daemon background processes are active, the loop sleeps at zero tokens awaiting `ProcessEvent`, `ChildEvent`, `Down::InboxReady`, or `Down::Cancel` instead of ending the turn and killing processes. Replace static read-only flags with a per-call predicate `is_read_only_parallel(&Call) -> bool` covering `file_read`, `find`, `ls`, `grep`, `web_search`, and `manage_process(list | status)` (keeping `manage_process(send_input | kill)` serial!). Run contiguous read-only calls concurrently in `guffbolt/src/drive/call.rs` bounded at 8 concurrent calls (matching guest vsock concurrency limit), preserving exact `step.calls` index order in the transcript and cancelling remaining calls cleanly on `Down::Cancel`.

In `afr_agent`, move `DurableTask` decision-model evaluation (`assess_durable_task`) from per-step `after_group` to `on_answer`, slice yield, and explicit completion/wait boundaries, keeping `incorporate_durable_task_inputs`, `reconcile_durable_task_effects`, and cumulative `max_model_nanos` checks active on every step.

- **Dimension 2.1** — contiguous read-only calls overlap concurrently (in `step.calls` order) while mutating calls serialize and cancellation aborts cleanly → Test `test_drive_runs_read_only_tools_parallel_ordered_and_cancels_cleanly` (unit, `guffbolt`): issue 3 `file_read`/`manage_process(status)` calls followed by 2 file edits → reads overlap concurrently (barrier-proven), results land in original call index order, edits run serially, and injecting cancellation aborts in-flight parallel reads. False pass rejected: running reads serially or reordering transcript outputs.
- **Dimension 2.2** — assistant text with active non-daemon process parks at zero tokens until `ProcessEvent::Exited` or cancellation wakes the loop → Test `test_drive_waits_reactively_at_zero_tokens_for_background_process` (unit, `guffbolt`): start background process, return assistant text with no tool calls → zero model calls while waiting, wakes once on `ProcessEvent::Exited` (and wakes/aborts immediately on cancel). False pass rejected: killing the process on assistant text or polling.
- **Dimension 2.3** — durable task defers decision calls to boundaries while enforcing `max_model_nanos` and input reconciliation every step → Test `test_durable_task_defers_decision_to_boundary_and_checks_max_model_nanos` (unit, `afr_agent`): run 4 tool steps before answer → 1 decision call (not 4), inputs reconcile on step 2, and exceeding `max_model_nanos` on step 2 halts immediately. False pass rejected: skipping `max_model_nanos` between boundaries.

### §3 — Cross-turn async subagents on `exec.lanes` (`define_subagent`, `invoke_subagent`, `send_message`, `manage_subagents`)

Store reusable role definitions in `exec.subagent_roles` (`root_lane_id`, `name`, `description`, `system_prompt`, `write_tools`, `mcp_tools`, `subagent_tools`; duplicate `name` returns HTTP 409 `UZ-SUBAGENT-002`). Built-in `type_name` catalog provides `research`, `coder`, and `verifier`; `role` is the per-invocation instance label. Enforce strict privilege intersection on every `define_subagent` and `invoke_subagent(model?)`: a child can NEVER receive tools, egress, secrets, or models outside its parent's `ExecutionPolicy` (HTTP 403 `UZ-SUBAGENT-003`). Enforce `max_subagent_depth = 2` and `max_concurrent_subagents = 8` (bumping `[tools] max_open_subagents` default from `6` to `8`, infra-bounded so worst-case fan-out `8² = 64` fits one runner host's 64 worker slots, returning HTTP 400 `UZ-SUBAGENT-001` past limit).

Pin the three workspace modes: `inherit` clones parent's latest committed checkpoint (or fresh repo head if none) into a read-only child (`write_tools = false`); `share` clones host NVMe mirror + parent checkpoint onto `agentsfleet/subagent/<child_id>` and stores its diff overlay in its committed checkpoint on settle so the parent merges it cleanly via runner-mediated checkpoint merge across same or different hosts; `branch` keeps an independent branch and checkpoint lineage. On child settle or child `Ending::Waiting` (`ask_user`), the daemon atomically inserts a fenced `subagent_msg` into the parent's `exec.inbox` (cancelling matching `M266_001` timers and setting `ready_at` inside the same lane-locked tx so concurrent parent settle cannot lose the wakeup; child boot failures also wake the parent with an error `subagent_msg` so parents never sleep forever). `manage_subagents(kill | kill_all)` runs a PostgreSQL recursive CTE under lane locks (blocking concurrent depth-2 spawns), cancels all descendants, emits `Down::Cancel`, and marks unreferenced checkpoints for Garbage Collection (GC). Roll all child `billing.usage_events` into shared `TenantTranche` and owning durable-task `used_model_nanos`, emitting `Down::Cancel` to parent and all children on budget exhaustion. Keep standalone `guffbolt`'s `Child.inbox` fixed inside `Census` while deleting `RecoverySkip::BusyChildren` from `afr_agent`.

- **Dimension 3.1** — `guffbolt` standalone `Census` preserves unread `Child.inbox` across serialize/restore → Test `test_guffbolt_census_preserves_child_inbox` (unit, `guffbolt`): queue unread messages on an in-process child, serialize `Census`, restore → all unread inbox items survive verbatim. False pass rejected: coupling `guffbolt` to daemon crates.
- **Dimension 3.2** — two `share` subagents isolate workspaces, hand back diffs across hosts without file clobbering, and wake sleeping parent (including on child `Ending::Waiting` or boot failure) → Test `integration_share_subagents_isolate_handback_escalate_and_wake_parent` (integration, `afd_fleet` + `afr_supervisor`): parent spawns two `share` children on overlapping files and ends turn → parent slot frees, zero `BusyChildren` skip, child settle atomically writes `subagent_msg` + cancels parent timer (even racing concurrent parent settle), child `Ending::Waiting` escalates via `subagent_msg` instead of `QUESTION_PENDING`, and simulated child boot failure wakes parent with failure notice. False pass rejected: sharing one `/workspace` or losing wakeup on concurrent settle.
- **Dimension 3.3** — fenced `send_message` wakes idle children, honors `operation_id` retries, and rejects stale fences, foreign workspaces, and capability/model escalations → Test `integration_subagent_fencing_idempotency_and_privilege_intersection` (integration, `afd_api_runner` + `afd_fleet`): retry identical `operation_id` → idempotent single spawn/message; send to idle child → child wakes; send with stale fence (409), foreign workspace (404), duplicate role name (409 `UZ-SUBAGENT-002`), or disallowed write tool/model (403 `UZ-SUBAGENT-003`) → zero state mutation. False pass rejected: allowing child capability escalation.
- **Dimension 3.4** — depth/fan-out caps, recursive CTE `kill` racing depth-2 spawn, and parallel budget exhaustion `Down::Cancel` pass → Test `integration_subagent_caps_recursive_kill_race_and_budget_cancel` (integration, `afd_fleet`): exceed depth 2 or 8 concurrent children → 400 `UZ-SUBAGENT-001`; kill depth-1 child while racing a depth-2 spawn → recursive CTE cancels parent + grandchild with zero orphan; exhaust task `max_model_nanos` across parallel children → `Down::Cancel` emits to parent and every active child. False pass rejected: omitting budget-exhaustion `Down::Cancel` or orphaning depth-2 child.

### §4 — CLI and Web App rendering for background processes and subagent lifecycle

Expose `subagent_spawned`, `subagent_messaged`, `subagent_settled`, `process_started`, and `process_exited` tail frames (each carrying `turn_id`, `parent_lane_id`, `child_lane_id`/`process_id`, `role`, `workspace_mode`, and `status`) plus `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/subagents`. Update `cli/src/commands/fleet/` (`steer` via SSE matching `turn_id`, `logs` via REST `/turns` + `/subagents`) at 100% coverage, and update `ui/packages/app/` (`turns-types.ts`, `turns.ts`, `app/live/`, `lib/streaming/`, `components/domain/activity/`) to fold frames idempotently across backfill at 100% coverage.

- **Dimension 4.1** — CLI `steer` (SSE) and `logs` (REST) render subagent and process frames cleanly in terminal (TTY) and `--json` modes → Test `test_cli_renders_subagent_and_process_frames_tty_and_json` (unit, `cli`): feed new frames carrying `turn_id` into `steer` and REST payloads into `logs` → clean TTY lines and verbatim JSON in `--json` mode at 100% coverage. False pass rejected: dropping frames missing `turn_id` handling.
- **Dimension 4.2** — Web App streaming reducer folds subagent and process frames idempotently across reconnect backfill → Test `test_app_stream_folds_subagent_and_process_frames_across_backfill` (unit, `ui/packages/app`): dispatch live frames + duplicate backfill rows → exact deduplicated cards at 100% statement/branch/function/line coverage. False pass rejected: duplicating cards on reconnect.

### §5 — End-to-end verification, 20-case behaviour evaluation, and documentation

Run an end-to-end scenario on live daemon, PostgreSQL, Neural Autonomic Transport System (NATS), Linux runner, and built `agentsfleet` CLI exercising `run_command`/`manage_process`, parallel read-only tools, and two `share` async subagents across zero-token sleeps. Add the 20-case grounding and zero-polling evaluation suite in `guffbolt`, regenerate `public/openapi.json`, and update architecture docs.

- **Dimension 5.1** — end-to-end `manage_process` + async `share` subagents + zero-token parent sleep + CLI observation pass on live stack → Test `integration_e2e_manage_process_and_async_subagent_orchestration` (e2e, `af_e2e`): steer via built CLI to run a background build, spawn two `share` subagents, sleep until both reply, and summarize → zero polling turns, zero orphan cgroups, incremental SSE (`STR`), and exact wallet rollup. False pass rejected: mocking subagents or bypassing built CLI.
- **Dimension 5.2** — 20-case behaviour evaluation proves 100% ID grounding and ≥ 95% zero-polling compliance → Test `test_eval_event_driven_tool_instructions` (unit, `guffbolt`): run all 20 golden cases in `rustd/guffbolt/tests/fixtures/event_driven_eval_cases.json` → asserts 100% zero-fabricated-ID grounding (P0 failure on any miss) and ≥ 95% zero-polling compliance, exiting 0 only when both thresholds pass. False pass rejected: treating fabricated `process_id` or `conversation_id` as a non-fatal warning.

## Interfaces

- **Guest wire (`af_guest_wire`):** `process/spawn` adds `daemon: bool` and `tty: bool`; `process/list` -> `Vec<{ process_id, cgroup, daemon, status, elapsed_ms }>`; `process/status { process_id }` -> `{ status, exit_code?, elapsed_ms }` (output tail buffered in host `afr_guest_client` / `Sessions` up to 512 KiB).
- **`guffbolt` traits:** `EventWaitSource::next_event(&mut self) -> Option<RuntimeEvent>` and `SubagentBackend::{define, invoke, send_message, list, kill, kill_all}` keeping `guffbolt` free of workspace dependencies.
- **Agent tool schemas (`guffbolt` / `afr_tools` / `afd_gate`):**
  - `run_command`: `{ command_line, cwd?, wait_ms_before_async?: u64, notification_timeout_ms?: u64, daemon?: bool, tty?: bool, max_output_tokens?: u32 }`
  - `manage_process`: `{ action: "list" | "status" | "send_input" | "kill", process_id?, input? }`
  - `define_subagent`: `{ name, description, system_prompt, write_tools?, mcp_tools?, subagent_tools? }`
  - `invoke_subagent`: `{ type_name, role, prompt, model?, workspace?: "inherit" | "share" | "branch" }`
  - `send_message`: `{ recipient, message }`
  - `manage_subagents`: `{ action: "list" | "kill" | "kill_all", conversation_ids? }`
- **Runner-daemon HTTP (`afd_api_runner`, all require `fencing_token: u64`, `operation_id`, `garde` bounds, RFC 7807 `UZ-*` errors):**
  - `POST /v1/runners/me/runs/{run_id}/subagent_roles` (`201` / `409 UZ-SUBAGENT-002` / `403 UZ-SUBAGENT-003`)
  - `POST /v1/runners/me/runs/{run_id}/subagents` (`201 { conversation_id }` / `400 UZ-SUBAGENT-001` / `403 UZ-SUBAGENT-003`)
  - `POST /v1/runners/me/runs/{run_id}/subagents/messages` (`{ recipient_lane_id, message }` supporting parent, child, and sibling recipients; `202` / `404` / `409`)
  - `GET /v1/runners/me/runs/{run_id}/subagents`, `DELETE /v1/runners/me/runs/{run_id}/subagents/{child_id}`, `DELETE /v1/runners/me/runs/{run_id}/subagents` (`kill_all`)
- **Tenant read & SSE (`afd_api_tenant` / `afd_api_wire`):** `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/subagents` plus SSE frames `subagent_spawned`, `subagent_messaged`, `subagent_settled`, `process_started`, `process_exited` (each carrying `turn_id`, `parent_lane_id`, `status`, and optional `counters`).

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Double-forked / `setsid` orphan escapes kill | failure | Process leaves leader `pgid` | `afg_agent` writes `1` to `proc-<id>/cgroup.kill` and `rmdir`s; `prove_quiescent` returns `Ok(())` | `test_sub_cgroup_kill_eliminates_setsid_orphans_and_allows_quiesce` |
| Turn-end stop or host migration stops `daemon` | failure | Firecracker `ParkMode::Stop` destroys guest RAM | Next turn injects `daemon_stopped_on_migrate` notice naming stopped commands | `test_command_auto_backgrounds_events_and_daemon_migrate_notice` |
| Invalid `manage_process` ID or exited stdin | failure | Stale `process_id` or write after exit | Structured tool refusal naming the process ID; run continues | `test_manage_process_rejects_unknown_id_and_exited_stdin` |
| Cancellation during `EventWait` or parallel reads | failure | User stops turn mid-wait or mid-batch | `Down::Cancel` aborts wait and in-flight reads immediately | `test_drive_runs_read_only_tools_parallel_ordered_and_cancels_cleanly` + D2.2 |
| Child capability or model escalation | security | `define_subagent` / `invoke_subagent` requests disallowed tool/model | Daemon intersects with parent `ExecutionPolicy`; returns 403 `UZ-SUBAGENT-003` | `integration_subagent_fencing_idempotency_and_privilege_intersection` |
| Stale fence, foreign workspace, or retry blip | security | Superseded run, cross-tenant ID, or runner HTTP retry | `operation_id` deduplicates retries; stale fence 409; foreign ID 404 | `integration_subagent_fencing_idempotency_and_privilege_intersection` |
| Child `Ending::Waiting` or microVM boot failure | failure | Child asks a question or mirror/boot fails while parent sleeps | Daemon writes `subagent_msg` to parent `exec.inbox` waking parent instead of wedging | `integration_share_subagents_isolate_handback_escalate_and_wake_parent` |
| Depth/fan-out explosion or kill-vs-spawn race | capacity | Depth > 2, > 8 children, or depth-2 spawn races depth-1 kill | 400 `UZ-SUBAGENT-001`; recursive CTE kill under lane locks cancels all descendants | `integration_subagent_caps_recursive_kill_race_and_budget_cancel` |
| Budget overrun across parallel children | capacity | Parallel children exhaust wallet or `max_model_nanos` | Shared rollup pushes `Down::Cancel` to parent and all active children | `integration_subagent_caps_recursive_kill_race_and_budget_cancel` |
| Duplicate SSE frames on browser reconnect | failure | Reconnect replays backfill over live frames | Streaming reducer deduplicates cards by `child_lane_id`/`process_id` | `test_app_stream_folds_subagent_and_process_frames_across_backfill` |

## Invariants

1. **Zero orphan processes after `manage_process(kill)`:** Every guest command runs in `/sys/fs/cgroup/tenant/proc-<id>` and `kill` writes `cgroup.kill` then `rmdir`s once `populated 0` (`afg_entry` + `afg_agent`; counterexample: `test_sub_cgroup_kill_eliminates_setsid_orphans_and_allows_quiesce`).
2. **Strict parent-privilege ceiling:** No subagent role or invocation ever gains tools, egress, secrets, or models absent from its parent's `ExecutionPolicy` (`afd_fleet/src/subagent/`; counterexample: `integration_subagent_fencing_idempotency_and_privilege_intersection`).
3. **Standalone `guffbolt` isolation and independent child checkpointing:** `guffbolt` never depends on workspace crates (`cargo publish --dry-run` gate), and daemon-backed child lanes never trigger `RecoverySkip::BusyChildren` (`afr_agent`; counterexample: `integration_share_subagents_isolate_handback_escalate_and_wake_parent`).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `agentsfleet_subagents_invoked_total` | product | Cross-turn subagent invoked (`census.tsv` counter) | `workspace_mode`, `depth`, `outcome` | bounded enums only; zero prompt text or paths | `integration_share_subagents_isolate_handback_escalate_and_wake_parent` |
| `agentsfleet_background_processes_total` | operator | Command auto-backgrounds (`census.tsv` counter) | `daemon`, `exit_kind` (`exited`, `killed`, `migrated`) | zero args or stdout | D1.2 (`exited`/`migrated`) + D1.3 (`killed`) |
| `agentsfleet_subagent_messages_total` | operator | `send_message` admits cross-lane message (`census.tsv` counter) | `direction` (`parent_to_child`, `child_to_parent`, `peer`) | zero bodies or tokens | `integration_subagent_fencing_idempotency_and_privilege_intersection` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Sub-cgroup `cgroup.kill` eliminates `setsid` orphans as user 0 (§1) | `make test-coverage-kernel` (covers D1.1) | exit 0 | P0 | |
| R2 | `run_command`, `manage_process`, `daemon` notice, `EventWait`, parallel reads, boundary decisions, and `Census` inbox pass (§1–§3) | `make test-unit` (covers D1.2, D1.3, D2.1, D2.2, D2.3, D3.1 via `cargo nextest` `--all-features`) | exit 0 | P0 | |
| R3 | Cross-turn `share` subagents, fencing, privilege ceiling, caps, recursive kill, and budget cancel pass (§3) | `make test-integration` (covers D3.2, D3.3, D3.4) | exit 0 | P0 | |
| R4 | CLI and Web App render subagent and process frames at 100% coverage (§4) | `make test-unit-ts` (covers D4.1, D4.2) | exit 0 | P0 | |
| R5 | End-to-end background process + async subagent flow passes on live stack (§5) | `make test-integration` (`integration_e2e_manage_process_and_async_subagent_orchestration`) | exit 0 | P0 | |
| R6 | 20-case behaviour eval proves 100% grounding and ≥ 95% zero-polling (§5) | `make test-unit` (`test_eval_event_driven_tool_instructions`, D5.2) | exit 0 | P0 | |
| S1 | Declared lint gate green | `make lint-all` | exit 0 | P0 | |
| S2 | Declared unit suite green | `make test-unit` | exit 0 | P0 | |
| S3 | Declared integration suite green | `make test-integration` | exit 0 | P0 | |
| S4 | Version manifests aligned | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

### Behaviour evals

- **Grounding rule:** Tool instructions for `run_command`, `manage_process`, `schedule`, and `invoke_subagent` never instruct fabricating a `process_id`, `conversation_id`, or exit code absent from prior tool results.
- **Golden set:** 20 cases in `rustd/guffbolt/tests/fixtures/event_driven_eval_cases.json` covering slow builds, hung daemons, conflicting `share` edits, and polling temptations.
- **Ship threshold:** 100% ID grounding and ≥ 95% zero-polling pass, mechanically asserted by R6 (P0 exit 0).
- **Fallback:** Repeated `manage_process(status)` polling without intervening events returns a wait hint telling the model to end its step and await reactive wakeup.

## Dead Code Sweep

Root baseline at `9b5221cd4` has live hits across `afd_gate/src/policy/catalog.rs`, `afr_agent/tests/golden/offered_tools.json`, `afr_tools/src/`, `guffbolt/src/tools/`, `af_e2e/tests/integration_rust_runner_nested.rs`, and `afr_agent/src/engine/boundary.rs`.

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| Legacy `exec_command` / `write_stdin` polling tools | `git grep -n -w -e "exec_command" -e "write_stdin" -- . ':(exclude)docs/v2/**' ':(exclude)docs/reviews/**'` | no output |
| Legacy runner `spawn_agent` / `wait_agent` / `followup_task` / `list_agents` / `close_agent` / `interrupt_agent` | `git grep -n -w -e "spawn_agent" -e "wait_agent" -e "followup_task" -e "list_agents" -e "close_agent" -e "interrupt_agent" -- rustd/crates/` | no output |
| `RecoverySkip::BusyChildren` parent checkpoint skip | `git grep -n -w "BusyChildren" -- . ':(exclude)docs/v2/**' ':(exclude)docs/reviews/**'` | no output |

## Out of Scope

- Cross-host live guest RAM snapshots for `daemon` processes (Firecracker uses `ParkMode::Stop`; turn-end stop or migration emits `daemon_stopped_on_migrate`).
- Cross-workspace subagent delegation (subagents stay strictly inside one owning fleet and workspace).

---

## Product Clarity (authoring record)

1. **Successful user moment** — A user asks a fleet to refactor three modules and run tests; the fleet spawns parallel isolated subagents and a background test process, sleeps at zero tokens, and reports verified results.
2. **Preserved user behaviour** — Ordinary chat, approval gates, durable tasks, and `agentsfleet fleet steer` keep working with unchanged commands.
3. **Optimal-way check** — Promoting subagents onto `M266_002`'s `exec.lanes` and isolating guest processes in sub-cgroups removes polling, file clobbering, and `BusyChildren` blocks together.
4. **Rebuild-vs-iterate** — Clean replacement of split `shell`/`exec_command` polling and single-turn in-process runner subagents with `run_command`/`manage_process` and daemon-backed subagent lanes.
5. **What we build** — Guest sub-cgroups + `cgroup.kill`, `run_command`/`manage_process`, `EventWait`, parallel read-only tools, cross-turn async subagents, and CLI/User Interface (UI) rendering.
6. **What we do NOT build** — Cross-host Firecracker RAM snapshots or cross-workspace delegation.
7. **Fit with existing features** — Compounds directly with `M266_001` (timer early-cancel), `M266_002` (`exec.lanes` + shared tranches), and `M266_003` (fast NVMe mirror clones) while preserving standalone `guffbolt`.
8. **Surface order** — Guest, `guffbolt`, runner, and daemon runtime first, paired with CLI and Web App activity rendering.
9. **Dashboard restraint** — Show concise subagent role, workspace mode, and running/idle/settled status; hide raw cgroup paths and fencing tokens.
10. **Confused-user next step** — Cap, escalation, or missing-process errors name `manage_subagents(list)` or `manage_process(list)` as the exact recovery command.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Five bottom-up Sections covering guest sub-cgroups + `manage_process` (§1), `guffbolt` `EventWait` + parallel reads + boundary decisions (§2), daemon-backed cross-turn async subagents (§3), CLI/Web App rendering (§4), and live end-to-end + 20-case eval (§5).
- **Alternatives considered:** In-process git worktrees inside one guest VM (rejected: holds parent slot, shares one RAM/cgroup cap, blocks checkpoints on `BusyChildren`, and dies on turn end); longer `exec_command` timeout (rejected: still wastes LLM tokens and slot seconds on 5-minute builds); keeping per-step `DurableTask::after_group` decision calls (rejected: wastes 30s summary + decision calls on intermediate tool steps while `max_model_nanos` still guards every step); pushing `share` branches to remote GitHub (rejected: sandboxes hold no GitHub push credentials and pollute remote branches, whereas checkpoint overlay merge works across hosts safely); implementing Firecracker RAM snapshots for `daemon` processes (rejected: `ParkMode::Pause` does not exist and adds high image-size risk compared to explicit `daemon_stopped_on_migrate`).
- **Risks & limits:** `max_subagent_depth = 2` and `max_concurrent_subagents = 8` keep maximum fan-out (`8² = 64`) inside one runner host's 64 worker slots (`.orly/LOCAL.md`); moving `DurableTask` decisions to boundaries increases intra-slice drift window slightly (mitigated by per-step `max_model_nanos` + `incorporate_durable_task_inputs` checks); `share` merge conflicts surface cleanly to the parent agent.
- **Patch-vs-refactor verdict:** a **refactor** shifting process control and subagent lifecycles from synchronous in-turn polling to durable zero-token async lanes.

## Discovery (consult log)

- **Consults** — Event-driven runtime audit on `main` (`9b5221cd4`, Dec 07, 2026).
  > Owner (Indy, Dec 07, 2026 22:08 IST [16:38 UTC]): "Yes, i assume all M266 goes in 1 PR along with the orly 0.100.0 and toml config one" — context: confirmed bundling `M266_001` through `M266_004` pending specs in the combined `agentsfleet` Pull Request.
  > Owner (Indy, Dec 08, 2026): Approved renaming `manage_task` -> `manage_process`, `task_id` -> `process_id`, `TaskEvent` -> `ProcessEvent`, `task_started` / `task_exited` -> `process_started` / `process_exited`, and `agentsfleet_background_tasks_total` -> `agentsfleet_background_processes_total`, plus bumping `[tools] max_open_subagents` default from `6` to `8`.
- **Model reviews** — Elephant-Goldfish Model (EGM) review by `gemini-3-pro` (`research` subagent, Dec 07, 2026): 7 Blockers, 5 Majors, 3 Nits; 15 of 15 resolved (added `afg_entry`/`af_cgroup` `fsuid=1000` + non-recursive `cgroup.events` + `Sessions::is_quiescent` + `Ok(())`, aligned `daemon` lifecycle with Firecracker `ParkMode::Stop` + `daemon_stopped_on_migrate`, pinned `exec.subagent_roles` + `define_subagent` HTTP verb + privilege intersection, pinned `inherit`/`share`/`branch` handback, resolved `Child.inbox` vs `BusyChildren` cleanly across layers, fixed `afd_gate` + routes + `integration_*` + P0 R6 eval + root `Dead Code Sweep`, fixed `file_read`/`find`/`ls` + per-call `is_read_only_parallel` + `max_model_nanos` + CLI `logs`/`steer` + `turn_id` SSE, removed harness name, and resolved `DOC-02`/`05`/`10` prose). Contested: none.
- **Open blockers** — none.
- **Deferrals and transfers** — none.
