---
type: explanation
audience: contributor
verified: 2026-12-23
executable: false
---

# Guffbolt tool performance and concurrency audit

Reviewed at `3421893bfa` on 23 December 2026.
Start with line counting, read scheduling and MCP startup.

Each has avoidable work on a user's critical path.
Keep writes, externally visible actions and dependent calls ordered.

## What actually runs

The [library catalog](../../rustd/guffbolt/src/tools/builder/catalog.rs#L43) contains 39 built-ins.
The [daemon policy](../../rustd/crates/daemon/afd_fleet/src/policy/catalog.rs#L12) offers 28 fixed tools plus four cross-turn subagent tools.

It conditionally adds three task tools, `notify` and `tool_search`.
The [runner](../../rustd/crates/runner/afr_tools/src/catalog/mod.rs#L137) supplies nine of the verbs outside the library.

Remote MCP tools vary by workspace.

| Name in a conversation | Meaning |
|---|---|
| `fire_write` | The registered name is `file_write`. |
| `spawn` | A [display name supported for recorded calls](../../ui/packages/app/components/domain/activity/tools/presentation/tool-call-shape.ts#L65) and a prototype example. No current built-in has that name. The guest's process spawn operation launches a program. |
| `spawn_agent` | Starts an in-process child in an embedding that enables the [seven local agent tools](../../rustd/guffbolt/src/agents/mod.rs#L60). These are absent from the current fleet policy. |
| `invoke_subagent` | The fleet operation. It creates a [durable child conversation](../../rustd/crates/daemon/afd_fleet/src/subagent/spawn.rs#L76) that can work independently across turns. |
| `followup_task`, `send_input`, `wait_agent` | For a local child, follow-up can wake it, input only queues text, and wait subscribes to one child's status. An idle wait consumes elapsed time without polling. |
| `send_message` | Enqueues text for a parent, child or peer conversation and wakes it. The human-facing tool is `message`. |
| `cron_add`, `cron_list`, `cron_update`, `cron_run`, `cron_runs`, `cron_remove` | Examples supported by the conversation renderer. The [registered tool](../../rustd/guffbolt/src/tools/schedule/tool.rs#L35) is `schedule` with create, list and cancel. Recurrence uses `cron_expression`. The old actions do not all have direct equivalents. |
| Linear and Sentry MCP names | [Examples in the reference](../human_app.html#tool-mcp__linear__list_issues). A connected server advertises operations. The [generic adapter](../../rustd/guffbolt/src/tools/mcp/mod.rs#L173) constructs `mcp__<server>__<operation>`, sanitizes it and truncates it to 64 characters. There are no vendor-specific Guffbolt implementations for these examples. Preserve the server identity in UI labels to disambiguate operations. |

## Evidence and priorities

Three local probes used Rust 1.100.1.
Timings below exclude model calls, network traffic, database, guest transport and storage.

They establish scaling and scheduling behavior.
Production latency, throughput and memory under load remain unmeasured.

### 1. Stop diffing against an empty file

[File writes](../../rustd/guffbolt/src/tools/files/mod.rs#L161) read the old file to report line changes.
A missing file becomes empty text.

[Line counting](../../rustd/guffbolt/src/tools/files/changes.rs#L131) collects both sets of lines, trims a common prefix and suffix, then runs Myers' algorithm synchronously before the write.
For N remaining lines and edit distance D, this can take O(ND) work and O(N) space, assuming constant-cost line comparisons.

Adding N lines to an empty file already visits a quadratic number of diagonals.
A large comparison can block other futures on the executor thread.

Optimized Rust, median of seven runs after a warmup.
Each line was eight repeated ASCII characters plus newline.

The replacement case changed every line.
The probe used the original `line_counts` and `shared_lines` functions.

| Lines per file | Empty to new | Complete replacement |
|---:|---:|---:|
| 500 | 1.43 ms | 8.47 ms |
| 1,000 | 5.20 ms | 32.74 ms |
| 2,000 | 20.93 ms | 70.78 ms |
| 4,000 | 86.12 ms | 357.30 ms |

A separate paired probe returned zero shared lines immediately when either trimmed side was empty.
It matched all 116,281 ordered pairs of 341 short inputs.

They included ASCII, blank CRLF lines and Unicode text.
For 4,000 newly added lines the median fell from **48.47 ms to 0.048 ms** in that run.

The earlier table and the paired probe ran under different host load.
Compare only values within the same run.

This measures the counter alone and leaves the full replacement case open.

Apply that early return first.
For entirely new files, count lines directly without allocating line vectors.

Keep exact counts for replacements.
Move large residual diffs to a bounded CPU pool with cancellation checks.

Test blank lines, CRLF, missing final newline, append, truncate and full replacement against the current result.
Avoid parallel writes until path aliases and dependencies can be excluded.

### 2. Refill the read queue as each request finishes

[Dispatch](../../rustd/guffbolt/src/drive/call.rs#L63) groups consecutive eligible calls from one model step.
The complete list is `file_read`, `find`, `ls`, `grep`, `web_search` and `manage_process` list or status.

A write or unclassified tool separates groups.
[The queue](../../rustd/guffbolt/src/drive/parallel.rs#L24) permits eight futures.

Its ordered buffer can hold completed work behind one slow call.
The whole group finishes before the loop records results and awaits each `called()` hook.

[The runner](../../rustd/crates/runner/afr_agent/src/loop/conversation.rs) can checkpoint there.
This is async overlap, with no automatic CPU parallelism.

A deterministic Tokio virtual-clock probe used the same futures-util 0.3.34 combinator, 24 reads, 200 ms for the first and 20 ms for each other read. Both cases retained index order in the final results.

| Width 8 | Ninth read admitted | Group complete |
|---|---:|---:|
| Ordered buffer | 200 ms | 240 ms |
| Refill on completion, then restore order | 20 ms | 200 ms |

Use a lazy indexed stream and completion-order polling with slots indexed by input position.
Preserve call IDs, transcript order, observer events, write barriers and cancellation semantics.

On cancellation, emit only the valid contiguous prefix and drop outstanding work.
Limit retained bytes as well as in-flight requests.

Test a slow first call, cancellation with gaps, repeated IDs, mixed reads and writes and checkpoint timing.
Existing [parallel tests](../../rustd/guffbolt/tests/public_api/event_wait_and_parallel.rs#L127) exercise three concurrent reads and ordered writes, below the refill threshold.

### 3. Overlap independent MCP server connections

[Run setup](../../rustd/crates/runner/afr_tools/src/backed/mod.rs#L131) discovers servers before exposing the deferred search catalog.
[Each server](../../rustd/crates/runner/afr_tools/src/backed/mcp.rs#L109) connects and lists its tools before the next begins.

The 15-second timeout is per server.
Four timeouts can consume about 60 seconds of connection time, excluding registration and any enclosing deadline.

This is an upper-bound scenario, not an observed outage.

Use limited concurrent discovery, preserving configured order for registration, duplicate names and search ties.
Keep per-server timeouts and failure isolation.

Scope authorization to each endpoint.
Measure time waiting on the shared egress lock, which covers schema scrubbing and some asynchronous [request preparation](../../rustd/crates/runner/afr_tools/src/egress/mod.rs#L121).

Never hold that lock across remote discovery.
Do not assume remote operations are safe to reorder based on their names.

Verify retries, masking, name collisions and partial failures.

### 4. Avoid rereading file prefixes

[File reads](../../rustd/guffbolt/src/tools/files/read.rs#L95) fetch up to the configured byte ceiling before applying line offset and limit.
The [guest](../../rustd/crates/guest/afg_agent/src/server/files/mod.rs#L77) reads from byte zero with one extra byte to detect truncation.

The [default](../../rustd/crates/protocol/af_guest_wire/src/protocol/mod.rs#L95) is 8 MiB.
Even a one-line reply can move an entire capped file.

For P pages of a B-byte file, the transfer can reach P × B.
Eight simultaneous near-limit reads can move 64 MiB before framing and copies.

The isolated `Page::of` probe used a resident string, 16-byte lines, 100 lines per page and a 10,000-byte page budget.
Reading 32, 64, 128 and 256 pages took 2.16, 7.61, 16.98 and 82.30 ms respectively.

Repeatedly skipping from line one visits a quadratic number of lines over a full paged traversal.
The probe excludes repeated byte transfers and UTF-8 conversion.

Return the window and a continuation offset from the guest, rechecking path safety and file identity on every request.
Invalidate cursors after changes, including shell writes.

Keep long-line, malformed UTF-8 and truncation semantics.
Compare bytes per returned line and instrument repeated reads before adding a cache.

### 5. Separate independent network reads from mutations

[Web search](../../rustd/crates/runner/afr_tools/src/egress/web.rs#L21) releases the policy lock during the vendor request.
Separate queries can overlap.

Within a query the [daemon](../../rustd/crates/daemon/afd_fleet/src/run/web/search.rs#L39) tries providers sequentially under a common deadline with authorization, cooldown, reservation and replay checks.
Racing providers would duplicate paid requests and disclose queries more widely.

[`web_fetch`](../../rustd/crates/runner/afr_tools/src/egress/web.rs#L74) is serial today.
Independent pages are the strongest additional network candidate.

Bound concurrency per origin and per run, retain the original deadline, check each redirect, enforce masking and cap aggregate response bytes.
Measure throttling, memory, duplicate requests and source ordering across local reads and daemon extraction.

Keep redirect hops sequential.
Generic `http_request` calls can mutate state or use credentials.

## Coverage of the remaining work

The following tables complete the 39 built-ins, nine additional runner verbs and dynamic MCP surfaces.
Unless listed in the read queue above, calls are ordered within one model step.

A tool can still start independent work that outlives the call.
Complexity describes visible application work and excludes opaque remote systems.

| Files, processes and browser | Cost and recommendation |
|---|---|
| `file_edit` | [Each requested edit](../../rustd/guffbolt/src/tools/files/edit.rs#L106) searches the full input for uniqueness. E edits can scan B bytes E times, followed by O(E log E) ordering and the same diff as a write. Consider a single multi-pattern pass for large batches, preserving overlapping-match and first-error semantics. |
| `apply_patch` | [Plans hunks against an overlay](../../rustd/guffbolt/src/tools/files/apply_patch.rs#L166), then applies them in order and rechecks changed originals. Prefetch distinct initial files under a byte budget. Keep revalidation, moves, dependent hunks and writes ordered. |
| `ls`, `find`, `grep` | Library read-batch members. Absent from the default fleet list. Cost tracks entries, paths or searched bytes. Multiple independent scans can saturate storage. Measure traversal and deduplicate identical requests before adding workers. |
| `image` | [Reads the bounded source and decodes synchronously](../../rustd/guffbolt/src/tools/files/image_codec.rs#L119), even when returning original bytes. Cost scales with pixels, encoding and resize. The decoder allows 128 MiB per image. Eight such allowances sum to 1 GiB before other buffers. Offload with a shared memory budget and a bounded CPU pool. Preserve malformed-image rejection and metadata. |
| `browser_open`, `browser`, `screenshot` | [Operate on shared page state](../../rustd/guffbolt/src/tools/browser.rs#L106). Keep navigation, input and capture ordered. Only overlap independent work after capturing immutable bytes. |
| `run_command`, `git` | Commands may mutate the checkout. [A command can background](../../rustd/guffbolt/src/tools/process/run_command.rs#L106) and continue during later calls. Avoid speculative execution. [Run-end session cleanup](../../rustd/guffbolt/src/tools/process/sessions/lifecycle.rs#L100) waits for each termination in sequence. Test bounded cleanup of independent processes with a shared shutdown deadline and exactly one exit event per process. |
| `manage_process` | List and status qualify for batching. [List](../../rustd/guffbolt/src/tools/process/sessions/mod.rs#L284) holds the book lock while collecting and sorting open and finished records. Merge two ordered maps in O(N) or sort after unlocking. Status looks up a tree entry, renders a bounded tail and **mutates** usage and poll counters. Keep per-process ordering for exact poll warnings. Send input and kill are barriers. |

| Memory, timing and coordination | Cost and recommendation |
|---|---|
| `memory_store`, `memory_forget`, `memory_list`, `memory_recall` | [Run memory](../../rustd/crates/runner/afr_tools/src/generic/memory.rs#L124) uses a reader/writer lock. List scans entries. [Recall](../../rustd/crates/runner/afr_memory/src/loaded.rs#L267) can hold the read guard across a remote lookup, then linearly compare each extra hit against accumulated hits. Snapshot the query under the lock and revalidate superseded keys after await. Consider a key set if measured hit counts justify it. Maintain read-after-write ordering. |
| `schedule` | One daemon action per call. List is a possible batch candidate. Preserve creation, cancellation, idempotency and one-shot yield ordering. Recurring work runs later. |
| `message`, `notify`, `ask_user`, `update_plan` | Preserve human-visible order, deduplication and waiting state. Rendering plan steps is linear in the size of the plan. Parallelism adds little here. |
| `current_time`, `sleep` | Library only. Clock read is constant work. Sleep awaits a timer and can wake on input. Preserve it as an explicit barrier. |
| `spawn_agent`, `list_agents` | Local starts can overlap child execution. The [step](../../rustd/guffbolt/src/drive/call.rs#L65) clones history when it sees a spawn, even for no-history forks. [Forking](../../rustd/guffbolt/src/agents/fork.rs#L12) can scan and copy history again per child. Defer the snapshot until needed, share immutable history and index turn starts. Listing walks registered children. |
| `send_input`, `followup_task`, `wait_agent`, `interrupt_agent`, `close_agent` | [Registry](../../rustd/guffbolt/src/agents/registry/tools.rs#L13) uses a short shared lock for child state. Wait releases the lock before awaiting watch changes. Multiple waits serialize parent progress while children can already overlap. Consider wait-any with one deadline when an embedder needs it. Preserve lifecycle order for each child. |
| `define_subagent`, `invoke_subagent`, `send_message`, `manage_subagents` | Preserve definition-before-use, [parent locks and caps](../../rustd/crates/daemon/afd_fleet/src/subagent/spawn.rs#L167), [inbox order and commit-before-wake](../../rustd/crates/daemon/afd_fleet/src/subagent/message.rs#L71). Measure lock wait before parallelizing separate recipients. List is a potential snapshot read. Kill and kill-all must retain [tree fencing](../../rustd/crates/daemon/afd_fleet/src/subagent/kill.rs#L207). Prefer event-driven completion over repeated lists. |
| Runner-only `fleet_activity`, `trigger_list` | Independent reads could overlap once authorization, consistency and response budgets are tested. |
| Runner-only `fleet_steer`, `trigger_add`, `trigger_remove`, `request_access`, `task_start`, `task_input`, `task_control` | Keep ordered. These send work, change permissions or trigger state, wait for human input or alter durable task state. |

## MCP lookup and dispatch

* [Tool search](../../rustd/guffbolt/src/tools/search.rs#L71) rebuilds lowercase strings on every query, searches each for each word, sorts all M hits in O(M log M) and then truncates.
  Precompute normalized text at registration and use stable top-K selection.

  Preserve server order for ties.
  Search updates which schemas the model will see.
* [Router specs](../../rustd/crates/runner/afr_agent/src/router/mod.rs#L75) scan every held tool, locking the loaded-name set once per lookup.
  [Dispatch](../../rustd/guffbolt/src/tool/mod.rs#L165) linearly searches offered then held tools.

  Snapshot loaded names once, index by name and keep ordered vectors for deterministic prompts.
  Test sanitized and truncated name collisions before changing precedence.
* [Resource listing](../../rustd/guffbolt/src/tools/mcp/resources.rs#L132) already uses `try_join_all` for `list_mcp_resources` and `list_mcp_resource_templates` without a local fan-out limit.
  `read_mcp_resource` targets one server.

  These helpers are separate from the fleet catalog.
  Bound fan-out where enabled and retain failure handling.
* Treat arbitrary `mcp__*` calls as ordered unless a trusted policy establishes independence. Server-provided labels alone cannot guarantee read-only behavior.

## How to verify improvements

1. Measure p50 and p95 time to first model request, first result and final result.

   Track queue, tool and lock times, guest bytes, peak memory and cancellation latency.
   Record only tool family and outcome.

   Exclude file names, URLs, credentials, query text and raw arguments.
2. Exercise 1, 8, 9 and 24 reads with skewed delays, cancellation and an intervening write. Compare ordered transcripts and checkpoint recovery. Verify the runner emits each result once.
3. Use mock MCP endpoints for fast, slow, unreachable and duplicate-name servers. Check the first request waits only for bounded discovery and that failure isolation, masking and stable ordering survive.
4. Run small and large writes, multi-edit replacements, high-offset reads and mixed image batches under constrained memory. Compare bytes, reported line counts and task responsiveness. Repeat with Firecracker and service telemetry before claiming production gains.
