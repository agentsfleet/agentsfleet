# Hosted dev reliability and capacity checks

Use this alongside [aft-readiness](SKILL.md). Run only the cases within the agreed scope and budget.
Keep all human decisions, planned disruptions and cleanup within the owner's instructions.

The checks describe observations and test fixtures. They do not restrict product behavior.

## Release and budget evidence

1. Fetch `origin/main`. Resolve each required pull request from its explicit number, branch or linked sibling.
   - Check that its base is `main`, it merged, and its merge commit is an ancestor of the fetched head.
   - Record the pull request links and commit IDs. Leave an unidentified sibling unresolved.
2. Read the newest `deploy-dev.yml` run for `main` at that head. Record the run URL and attempt.
   - Require success for the whole run and its `acceptance-e2e`, `acceptance-cli`, `qa` and `qualify-release` jobs.
   - A previous successful run cannot qualify a later commit. Wait for an active run and report a failure.
3. From a clean `main` checkout, set `QUALIFIED_SHA` to the full commit ID verified above.
   If either revision differs, qualify the new head before continuing.

   ```bash
   git pull --ff-only origin main &&
     test "$(git rev-parse HEAD)" = "$QUALIFIED_SHA" &&
     test "$(git rev-parse origin/main)" = "$QUALIFIED_SHA" &&
     (cd cli && bun install && bun run build) &&
     export AFT_CLI="$PWD/cli/dist/bin/agentsfleet.js" &&
     bun "$AFT_CLI" --version
   ```

   Expect the version from `VERSION` on the qualified revision. Use `bun "$AFT_CLI"` for every command-line interface (CLI) call.
   - Record the CLI path, version, Git revision, active model, daemon and runner versions.
   - Record time in Coordinated Universal Time (UTC) and Indian Standard Time (IST).
   - Compare the deployed commit or verified build tree with the reviewed tree. Record any separate build or merge revisions.
4. Read back both dev origins, health, tenant, dedicated workspace IDs and the recorded actor IDs. Confirm Prometheus, Loki and Tempo can each return dev evidence.
   - Read credentials at runtime. Keep raw tokens, connection strings, signed links and attachment contents out of logs.
5. Keep one run ledger through pauses, deployments and retests. Record the original balance, each verified external grant exactly once and the current balance in integer nanos.
   - Aggregate spend equals the opening balance plus verified grants minus current balance. A grant does not raise the budget.
   - Record the owner's aggregate ceiling, time and per-track ceilings. Account for pending work and other activity on the shared wallet.
   - If balances disagree, stop new admissions and reconcile with the owner. Never grant credit or initiate a payment.
6. Preserve the original journal. For a resumed controller check its lock, process state, last advancing receipt, unresolved operations, known gates and spend.
   - A zombie process is dead. Reconcile uncertain admissions by their operation IDs before recovery. Never replay an ambiguous request.
   - Give a new build's retest its own journal linked to the original ledger.

## Message and checkpoint delivery

Capture workspace, fleet, actor, task, generation, conversation, parent, operation, turn, run, trace and delivery IDs when present.
Use a unique marker per job. Compare the intended recipient with the sender from the event envelope.

A tool success proves acceptance only. For runnable work, verify the queue entry, next assignment, observed result and final history.

| Case | Exercise | Required evidence |
| --- | --- | --- |
| Deliberate self-note | Send one marker to the current conversation from chat, a child and a running task in separate cases. | Each delivery ID maps to one following turn with the original sender and marker. A matching timer changes state once. |
| Task continuation | Save a checkpoint after writing a file and sending a note. Continue to the next generation. | A new run claims the original delivery once. Read the original file before writing. Verify its independently computed digest and the next derived result. |
| Task checkpoint files | List and download files from a committed durable-task checkpoint via `.../durable_tasks/{durable_task_id}/files` and `.../files/download?path=...` (both while active and after completion within the 14-day `FS10` window), then ask a plain chat turn on the same fleet about those files. | Listing returns sorted workspace entries with zero `history_objects` exposure; full and single-range (`206`) downloads match independently computed SHA-256 with `attachment` and `private, no-store` headers; traversal (`../`) returns `400`; directory, symlink, missing path, and cross-fleet access return `404`; follow-up plain chat never fabricates missing task files from memory. |
| Human control | Observe a blocked task with a pending note. Separately pause and resume a task with a pending note under the approved test plan. | A note cannot substitute for a human answer. Verify archival of superseded notes and zero assignments for them. A requested resume selects the new generation once. |
| Late reply | Deliver a child receipt while its task is blocked. Have an eligible user send the requested input. | The child receipt stays attributable. One new continuation receives the human input. No stale queue head hides it. |
| Fan-out | Ask two children for 127 × 61 and the sum from 1 through 1,000. Also run Track G's three-child case. Vary completion order. | Verify the distinct children, both receipts, results 7,747 and 500,500, and one parent synthesis. Separate automatic child completion from an explicit resend. |
| Gate resume | Record each question ID, asking turn, answer time, resumed turn and file digest. Compare a repeated question with a later independent task. | One answer resumes its intended work once. A pending question is a human checkpoint. Distinguish a repeated decision from a separate question. |
| Eligible source | Compare a signed-in user request with a machine-origin request under the deployed task rules. | Record the actual task ID and generation or the explicit refusal. An ineligible start cannot count as durable coverage. |
| Reconnect | Correlate a lost assignment before writer handoff, a delivered run present at reconnect and a missing run afterward. | An unsent assignment has zero charged runtime. A retained worker finishes once. Every missing attempt has an explained end, retry and bill. Match old and new connection IDs. |
| Fault window | During an approved daemon, runner, queue or database restart, keep a control and a measured cohort. | Record target identity, restart and recovery times, and overlapping attempts. Check each accepted operation and destination exactly once. Without overlap or verified target identity, report unverified coverage. |

Never-opened notes may be absent from visible history. When permitted, check the recorded IDs in `loops.done_turns` and confirm that `loops.runs` contains zero matching attempts.
Mark archival unverified if scoped evidence is unavailable.

For a live clarification, wait for the owner unless the exact scripted question, response, delay and scope were delegated.

Use the configured delay for that delegation. Keep overdue or different gates for human disposition.

An automated response window is separate from the product's question lifetime.

Join repeated sends to the next turn by delivery ID. Compare the body prefix when arguments are truncated, or the digest when available.

Record whether a message supplied new evidence, requested another step or repeated a finished answer.
Report purposeful self-messaging, repeated forwarding and duplicate transport delivery separately.

Reconcile distinct charge IDs by workspace, fleet, turn and run. Separate model and runtime cost, retries, cancellations and unrelated spend.

## Timers, processes and transfers

- For one-shot work, record requested time, time zone, scheduler ID, fire ID, callback turn and observed effect.
  - Check separately that a callback can deliberately create a timer and a schedule. Trace each new ID to its creating call.
  - Distinguish additional schedules from repeat delivery of the same fire. Keep the full 24-hour scheduler requirement.
- Start a local HTTP server with a unique response. Record command, process, sandbox, runner and checkpoint IDs.
  - Probe while alive, then check the old listener, original bytes and process output before any recreation at the next boundary.
  - A restarted server verifies a new process. Grade live process, saved files and restore independently against the documented lifetime.
- For a planned cancellation, record the request, terminal state and cleanup. Look for late markers, queued replies, leaked children and destination effects after the original deadline.
  - Keep test cancellations separate from operator interventions and unplanned failures.
- Through the rebuilt CLI and UI, upload distinct content using identical filenames in two fleets.
  - Include text, binary and a large multi-part transfer. Compare size, SHA-256, full download and ranged bytes against local originals.
  - Check later-turn readback, a cold restore, equal-length changed content and denied cross-fleet access.
  - Use synthetic data. Verify the file before a model can replace it. Preserve failed downloads as failures even when the preview opens.
- Compare repository metadata with a real read from the checkout. Capture the working directory, revision and tool exit status.
  - After a model credential change, verify a successful subsequent run. A configuration reload alone leaves recovery unverified.
- Compare timeline, tool detail, objective state and approval UI with backend receipts. For a channel-less timer, inspect the actual destination or explicit fallback.
  - Capture exact unmet goal criteria, inaccessible detail, unavailable outcomes and approval polling failures.

## Sustained trials

Keep the baseline six- and ten-fleet waves, additional business scenarios and mixed-load trials separate.

For a wave, record planned slots, busy and held skips, attempted requests, accepted turns and distinct participating fleets.

A sustained trial refills a fleet only after its prior turn settles. Count concurrent fleets using the union of runner spans per fleet.

1. Use two workspaces, separate actors and distinct fixtures. Freeze the trial plan, time window, latency objective and spend allocation in the ledger.
   - Select only idle, eligible fixtures. Log planned and actual sizes when the eligible population is smaller.
2. Start with a small control. For higher loads, try sizes 12, 16, 24, 32, 36, 40, 44, 48 and 52 as resources allow.
   - Repeat a size on independent inputs. Run multiple full cycles per trial. Keep the steady interval separate from ramp and drain.
   - To qualify sustained operation, repeat the candidate size for the agreed soak duration. Short trials are provisional.
3. Rotate billing reconciliation, incident log analysis and stock replenishment. Generate a unique comma-separated values (CSV) file and calculate expected results locally.
   - First save and compute from disk. Next read the same bytes, prove the digest, apply late rows in memory and recompute.
   - Grade file, command and answer evidence separately. Include attempted, failed and missing receipts in denominators.
4. Repeat by workload for actual durable continuations, subagent fan-out, background processes, transfers and mixed activity.
   - Record distinct peak children, active processes and tasks independently. Hundreds completed in sequence cannot establish hundreds in parallel.
5. For each distinct fleet, merge overlapping runner intervals. Use half-open intervals and count ends before starts at equal timestamps.
   - Report peak, time at each concurrency, low-percentile overlap, and the longest continuous interval at the candidate count.
   - Report trace coverage. A missing span leaves concurrency uncertain. An admitted batch is a separate measurement.
6. Compare successful and failed intervals on the same host, workload and release. Capture Fly machine ID, shared or dedicated central processing units (CPUs), CPU use and throttled time.
   - Include steal time where available, memory pressure, out-of-memory events and restarts.
   - Align runner slots, guest memory, disk, park and restore events, database waits, queue delay, command logs and trace IDs in UTC.
   - Separate deployment windows and compare with a stable-build control. Missing host metrics leave resource pressure unverified.
7. Identify the first observed failure size for each failure type and the largest repeated clean size.
   - Treat intermittent failures as observations. Do not infer a hard threshold or blame Fly from timing alone.
   - Recommend a workload-specific batch only when repeated trials meet the agreed duration, overlap, latency and correctness criteria.
   - If that evidence is missing, say **no safe sustained limit established**.

### Reconcile the evidence before comparing trials

Run the [offline checker](../../../scripts/soak_evidence.py) at the repository root.
Set `JOURNAL` to the directory holding the redacted trial and `STEADY_MS` to the measured steady window in milliseconds.
See [the checker tests](../../../scripts/soak_evidence_test.py) for sample records.

```bash
python3 scripts/soak_evidence.py "$JOURNAL/evidence/e2_harvest.json"
```

For example, the redacted 0.695.0 harvest returns exit 1 with these aggregate fields.

```text
"status": "inconclusive"
"streams_without_terminal": 258
"unclassified_admissions": 171
```

1. Compare `summary.total_admitted` with the sum of `buckets.*.admitted_total`.
   Reconcile differences against operation IDs, including replaced skips, timeouts and folded inputs.
   Keep processed admissions, cancellations and child turns separate.
2. Compare `sse.total` with `sse.saw_terminal` and check `sse.errors`. For every missing terminal
   observation, record the observer cutoff, last cursor, reconnect, cancellation or hold, and
   the authoritative turn read. Separate confirmed transport loss from an observer that stopped early.
3. For one host and steady interval, export independent normalized JSON Lines from the
   daemon assignments and runner events. Each issued row needs `run_id`, `turn_id` and
   `fleet_id`. Map the daemon field `agentsfleet_turn_id` to `turn_id`.
4. Include attempts active at the left boundary. Match every observed acquisition
   with its own completion, failure or stop, preserving retries and children as distinct runs.
   Observations have the same identifiers plus integer `start_ms` and `end_ms` relative to the
   steady interval.
5. Clip verified intervals to the window. Never infer an end from a missing record.
   Preserve the original receipts for grading and pass all three window options together.

```bash
python3 scripts/soak_evidence.py "$JOURNAL/evidence/e2_harvest.json" \
  --issued "$JOURNAL/issued.jsonl" --runs "$JOURNAL/observed.jsonl" --duration-ms "$STEADY_MS"
```

For the four-run fixture in the checker tests, the added fields include the following.

```text
"occupancy_ms": {"0": 20000, "1": 10000, "2": 70000}
"p10_fleets": 0
"peak_fleets": 2
```

- Exit 0 prints a report when the provided counts reconcile.
- Exit 1 prints an inconclusive report when the harvest shows unclassified admissions,
  missing terminal frames, stream errors, zero admissions or zero stream observations.
- Exit 2 prints an error to standard error for malformed counts, invalid intervals or
  inconsistent attempt sets. An issued run missing from `--runs` is an inconsistent set
  and produces no JSON report.

Confirm source coverage against the original journal and independent assignment count before
reporting time-weighted p10, peak, total and longest continuous milliseconds at each concurrency.
Idle time counts.

- Compare matched shell launches with omitted waits and explicit 5,000 ms controls.
  Probe a unique local response before claiming readiness. Check early failure, cancellation,
  final cleanup, command count and extra model calls.
- For checkpoint comparisons use identical history and workspace contents, both reused and changed.
  Verify file bytes and history after resume. Use [the run timing fields](../../../docs/architecture/observability.md#separating-a-slow-shell-from-a-slow-save).
- Sustain six and ten fleets before the larger trials above. Stop escalation on worse tails,
  missing coverage, rising queues, memory pressure, unexpected stale writes or lost effects.
  Stop admitting before either authorized budget expires, reserving time and spend for drain.
- Record actual p50, p95 and p99 with sample counts, provider mix, deployment revision and
  workload. If the budget only covers a short trial, report it as provisional.

## Tool coverage and evidence

Build a matrix from the deployed tool catalog, including Guffbolt tools and enabled integrations.

For each offered tool, record CLI and web entry points, eligible actor, real call ID, observed effect, isolation check and cleanup.
Classify unavailable tools and unapproved external actions explicitly. A catalog listing, mock response or unit test cannot establish a live pass.

Start with the [runner's tool list](../../../rustd/crates/runner/afr_agent/tests/golden/offered_tools.json) at the reviewed revision.
Compare it with the live catalog for each fleet. Add rows for new tools, dynamic app calls and Model Context Protocol (MCP) servers.

For private activity, check the authorized backend receipt without expecting the client to display private data.

| Tools | Real exercise and independent check |
| --- | --- |
| `file_write`, `file_read`, `file_edit`, `apply_patch` | Write distinct bytes to the same path in two fleets. Edit and patch one copy. Verify both hashes after a handoff. |
| `git`, `update_plan` | Inspect the sandbox checkout and complete a planned change. Compare the branch, diff and recorded plan with the actual working tree. |
| `run_command`, `manage_process` | Launch a loopback server. Inspect the process, request a marker and verify its exit and cleanup. |
| `define_subagent`, `invoke_subagent`, `manage_subagents`, `send_message` | Run the saved-role and prompt-only children. Check sender identity, self-delivery, parent synthesis, counts and costs. |
| `task_start`, `task_input`, `task_control`, `ask_user` | Trace the eligible source, task and answer IDs, checkpoint and next run. Verify the approved pause and resume. |
| `memory_store`, `memory_list`, `memory_recall`, `memory_forget` | Store a synthetic marker, find and recall it on another turn, then forget it. Verify its absence and the control fleet’s isolation. |
| `fleet_steer`, `fleet_activity` | Address another recorded fleet and read its activity. Match the intended recipient and one answer. |
| `schedule`, `trigger_add`, `trigger_list`, `trigger_remove` | Use an approved sandbox source. Correlate a single controlled event with its trigger, verify removal and check the scheduler cases separately. |
| `web_search`, `web_fetch`, `http_request` | Resolve a known test page, verify its content and check a masked echo against an approved host. Record no secret values. |
| `browser_open`, `browser`, `screenshot`, `image` | Follow a link in the guest. Compare a captured second page with an independent page marker and check the image readback. |
| `request_access`, `message`, `notify` | Check the access decision, authorized destination and exact receipt count. Respect the optional Pushover setting in H.6. |

Separate branch checks, hosted acceptance, live readiness and disruptive tests in the report.

## Reporting

Use one row per workload, build and requested size. Retain the underlying per-trial receipts.

| Workload and build | Requested | Trials and duration | Admitted and busy | Measured overlap and duration | Passes / attempts | p95 | Errors and timeouts | Missing files | Evidence gaps |
| --- | ---: | --- | --- | --- | --- | --- | --- | --- | --- |
| Fill from journal | | | | | | | | | |

Lead with verdict, blocking IDs, priority counts and fix order. Keep issue IDs stable across retests.
Rank P0 launch blockers, P1 fixes before general availability, P2 polish and optional P3 work by impact, frequency, cost and dependencies.

For each issue record the scenario, affected IDs, numerator and denominator, redacted evidence, reproduction steps, severity rationale and confidence.

Separate product defects, model behavior, test limitations and missing evidence. Label hypotheses.
Give the component, next diagnostic or engineering change, measurable regression condition, deployed revision and observed retest result.

Include outstanding gates, cleanup, canary and side-effect sweeps, and the original and latest run windows in UTC and IST.
