---
type: explanation
audience: contributor
verified: 2026-11-25
product_version: 0.90.0
executable: false
---

# Durable tasks: one objective kept going across runs

> Read this when a fleet must keep one objective going across runs, and to learn who decides it is done. Parent: [`README.md`](./README.md).

## What it is

A durable task is one objective a fleet accepted, with the completion statements that decide when it is done.
The fleet keeps its chat, memory, grants and triggers; the task adds objective state on top of them.
Each attempt is an ordinary run of a continuation turn, and a separate decision model judges after each attempt whether the task is done.

| Fact | Value | Source |
|---|---|---|
| Who starts a task | The fleet's own model, with `task_start`, from a person's message, a task stop report, or an automated event (`webhook`, `webhook_app`, `schedule_fire`, `timer_fire`) | `afd_fleet::durable_task::bindings` |
| Who judges it done | A decision model, from the task's statements | `af_providers::decision` |
| Tables | `fleet.durable_tasks`, `fleet.durable_task_items`, `fleet.durable_task_inputs`, `fleet.durable_task_effects` | `afd_db/schema` |
| Decision tables | `runner.decision_calls`, `runner.decision_payloads` | `afd_db/schema` |
| States | `ready`, `running`, `waiting`, `blocked`, `paused`, `done`, `cancelled` | `af_wire::durable_task::state` |
| Runs per fleet at once | Chat and tasks can run together. Each lane has at most one active attempt. | [Execution lanes](./thread_model.md#execlanes-and-runnerparks) |
| Slice per run | At most 10 minutes | `durable_task/run.rs` |
| Example fleet | [`release-scout`](../../tests/fixtures/fleets/release-scout.json) | prime fixture set |

```text
Fleet: Linkwarden repair
  chat row (id = fleet_id):  ordinary message ─► chat run ─► answer
  task A row (id = task_a):  repair PR X      ─► run A1 ─► wait ─► run A2 ─► done
  task B row (id = task_b):  investigate Y    ─► run B1 ─► blocked on access

Rows run beside each other; each row holds at most one active run at a time.
```

## Why it exists

Some work outlives one run: a repair that must wait for CI, or an investigation that spans hours.
A plain chat turn ends when its run ends, and a lost worker loses its place.
A task holds the objective, its limits and its progress in Postgres, so any runner can take the next attempt.

A greeting, a status question or a one-request answer needs no task.

## How it behaves

### How a task starts

```text
Person: "Fix the null-cart error until PR 88's checks pass"
   │
queued turn ─► chat run ─► fleet's model calls
   task_start {title, target, statements}
   │
POST L/durable_tasks/bindings   (one item, keyed by tool call)
   │
daemon checks source turn, target, statements, limits
   │
one transaction: one task item + task (ready) + staged continuation turn
   │
chat run stays ordinary and ends ─► continuation runs on the task's own row
```

`L` is the run route prefix `/v1/runners/me/runs/{run_id}`, and `F` is `/v1/workspaces/{workspace_id}/fleets/{fleet_id}`.
`task_start`, `task_input` and `task_control` are offered only when the runner is task-capable and the run carries a decision profile.
Each chat run receives the fleet's unfinished task records (title, state, generation, pull request, last commit, checks and last answer) in `prompt/tasks.rs`.

| Tool | Request it posts | What the daemon commits |
|---|---|---|
| `task_start` | A new-work item | One item row, a `ready` task with the call's statements, and a staged continuation turn |
| `task_input` | `{durable_task_id, text}` | One fleet-written input under the task's generation, cancelling any wait and queueing its continuation |
| `task_control` | `POST L/durable_tasks/{durable_task_id}/control` with `{action}` | Transitions the fleet's task (`pause`, `resume`, or `cancel`) under the calling run's fence |

The daemon refuses a binding, writing nothing, unless every check holds:

- The source turn is the run's head turn or one folded into it.
- The source turn is a person's message, a task stop report (`durable_task_report`), or an automated event (`webhook`, `webhook_app`, `schedule_fire`, `timer_fire`). Only an unauthorized caller or replay is refused (`UZ-DT-007`).
- A new item targeting an existing pull request (`ExistingPr`) deduplicates against any active task already holding that exact target so duplicate webhook deliveries do not fork concurrent tasks.
- A new item's target is valid and holds at least one statement, each with a stable key and nonblank text.
- A `task_input` text fits the run frame; oversized text is refused whole.
- A steer or control names an unfinished task of this fleet; anything else is `UZ-DT-001`.

Bindings are keyed by their tool call (`operation_id`), so one message can start or steer several tasks.
A refusal returns to the model, which may correct its call ([capabilities](capabilities.md#tools-that-change-the-fleet)).

### Completion statements

The statements are the task's own `questions`, stored on `fleet.durable_tasks` beside their `goal_digest`.
The fleet's model writes them in its `task_start` call, from the outcome the person described.
Each holds a stable key, a yes/no question, and what counts as `true` and as `false`.

A key is 1 to 64 ASCII letters, digits, `_`, `.` or `-`, unique within the task.
Question and criterion text is nonblank, holds no NUL byte and fits the text ceiling.
An empty list, a duplicate key or a missing criterion is refused, never filled in.

A person edits the statements on the task panel, which sends `PATCH F/durable_tasks/{id}` with `{questions, expected_generation}` and `If-Match`.
The edit writes new `questions` and `goal_digest` and raises the generation by one, so a decision prepared earlier is stale.
A stale tag answers 412 `UZ-DT-013`, a missing tag 428 `UZ-FLEET-003`, and an API key 403.

### How a task runs

Each attempt is a run of a continuation turn: `TurnKind::Continuation`, producer `DurableTaskContinuation`, actor `durable_task:<id>`.
The run gets a slice of at most ten minutes; the task's running time so far never shortens it.
The runner stops starting new work with three minutes left: one minute for the goal check, two for checkpoint and report.

At the end of each attempt, the decision model answers the task's statements and picks the next action.
The daemon then settles the task.

When every statement passes, the task ends as done, whatever the next action says.
The statements are the task's completion checks, and the daemon reads no check to grant or refuse done.
When any statement falls short, the next action decides.

| Next action | What the daemon does when a statement falls short |
|---|---|
| `CONTINUE` | Queues another continuation turn |
| `WAIT` | Arms a wait on the bound pull request's current head and frees the thread |
| `DONE` or `BLOCKED` | Blocks the task with reason `goal_blocked`, whatever the confidence |
| `CONTINUE` or `WAIT` below its thresholds | Blocks the task with reason `goal_uncertain` |

The goal check runs after every action group, so a stop can end a run partway through.
An unsure check partway through stops the run and asks the person too; the person's reply wakes the task and queues its next attempt.

A stopped task's reply is the model's own answer, then the cause and `agentsfleet fleet steer`.
A run reaching its time limit replies with the model's last answer and `"continuing"` (or `"continuing"` alone).

Every stop writes one `durable_task_report` turn (key `<task_id>:<generation>`) so the fleet chat reports back once.
An unknown choice, or a missing or non-finite number, leaves no goal report, and the task blocks as `completion_unverified`.

Task runs carry `durable_task_id` and `durable_task_title` on their history turns and render in labelled `TaskRunBlock` groups in the conversation.
If an unread input arrives while a task run settles, the daemon moves the task to `ready` and queues a continuation instead of blocking it.

Waiting frees the task's row; the fleet chat row stays free throughout so status questions run beside active tasks.
A task holds one wait on its own row (`fleet.durable_tasks.wait_*`), with the head and check runs read when it was armed.
Those are every app's latest check runs on that head: Actions, Vercel or Greptile alike.

If all checks have finished, the task continues immediately.
A failing check wakes a waiting task. A passing check leaves it waiting while other tracked checks still run.
A completion event without individual check details can wake the task directly.

The daemon checks the head again after saving the wait. It also rechecks GitHub every 30 seconds.
If the pull request closes or its head changes, the daemon clears the wait.

A person can send `task_input` to cancel the wait and queue the next attempt.

GitHub events must match the installation, repository and commit that the task is watching.
A redelivered body wakes the task once, keyed by its replay digest (`afd_fleet/src/durable_task/waits/wake.rs`).

Each attempt holds the grants approved for the fleet when that run is issued.
A grant approved while the task waits reaches its next run, and a revoked one is gone from it.
`done` and `cancelled` are final; a greeting or late event cannot revive them.

### Goal evaluation

The decision model only judges whether a task is done.
It never starts a task, links a message to one or widens access, and a plain message makes no decision call.
Its answers are typed probabilities, so the daemon compares numbers against thresholds instead of parsing prose.

| Primitive | Meaning | Use in the goal check |
|---|---|---|
| Noul | Probability, 0 to 1, that a yes/no statement is true | One per completion statement |
| Choice | The picked option with per-option probabilities and a confidence | The next action: `CONTINUE`, `WAIT`, `DONE` or `BLOCKED` |

A Noul near 0.5 means uncertain, not missing.
The daemon compiles each request from the task's statements, a `next_action` question for its native target, and the task state (`durable_task/decision/compile.rs`).
The objective, a span of the person's message, gives the business context.

The runner sends the completed action group whole first.
If the daemon refuses it as larger than the profile's `input_max_bytes` (`UZ-REQ-002`, before any reservation), the runner sends one summary of it instead.
A summary never satisfies a native publication or exact-head check.

The daemon accepts a report only for its recorded goal call and that call's profile thresholds (`decision/authorize.rs`).
A completion needs every statement's Noul at or above `statement_min_bps`, whatever the next action says.
A task bound to a pull request is done by its statements alone.

When the person asks for checks to pass, the fleet's model writes a statement for them and reads them with its tools.
The daemon adds no check requirement of its own.

A wait or a continuation needs its picked action to meet that action's probability and confidence thresholds.
A report that misses its rule is refused as ambiguous (`UZ-DT-007`).

The runner reports by `af_wire::decision::goal_next`, and the daemon authorizes every report by it, so none is refused as forged.
A `Blocked` report that names its goal call is a stop, and the daemon reads its cause from that call.
The daemon refuses a stop whose call holds the statements, clears a `CONTINUE` or `WAIT`, or belongs to another run.

Thresholds live in the profile's `GoalDecisionPolicy`, as integer basis points under question revision `dt-goal-v1`.
`statement_min_bps` decides done, and `continue_action` and `wait` each hold a probability and a confidence threshold.
Each profile carries its own numbers; nothing in code sets a default.

### Decision profiles

A decision profile names the provider, model, endpoint, vault reference, rates, thresholds and input limit.
Profiles are reviewed revisions in the model catalogue (`model.decision_revisions`).
An operator selects one per runner with `decision_model_id` on the runner's assigned policy.

```text
operator PATCH /v1/admin/runners/{id} {assigned_policy.decision_model_id}
        ─► heartbeat ─► run issue freezes the profile in exec.attempts.decision_snapshot
        ─► each goal call uses that snapshot
```

An edit reaches later runs; a call in flight keeps its recorded profile.
A run with no profile, or one the runner cannot serve, is offered no task tools.
A replacement runner may use another profile without changing the task's objective, history or limits.

Every read parses a stored profile strictly, so a field this build does not know fails the read.
An issue on a runner that selects the profile is refused as `profile`, logged once per revision, and its runner keeps its stream.
Every admin catalogue list and update on that profile fails.

The [model catalogue playbook](../../playbooks/operations/model_catalogue/001_playbook.md#replace-the-decision-model) replaces a profile.

One `DecisionEvaluator` trait in `af_providers` has one implementation, `DecisionClient`, with four wire adapters: TypeSafe, OpenAI, Perplexity and Cloudflare.
The daemon resolves the provider key from the platform-admin workspace's vault, chosen by `PLATFORM_ADMIN_WORKSPACE_ID`.
There is no tenant-key or runner-environment fallback, and the key never reaches the sandbox, the conversation or a checkpoint.

### Paying for a decision call

A goal call bills under the issuing run's work identity, as one usage line of kind `decision` with its own rates.
Before issuing a call, the daemon checks the payer's funds for USD 0.02 (`CALL_NANOS`) and reserves nothing.
Each physical call is billed once, on its receipt, whichever of the receipt, renewal or report delivers it.

A connect times out at 3 seconds and one physical request at 12 seconds (the `[provider]` decision keys in the [configuration reference](./config_reference.md)).
One logical decision gets 30 seconds, with one retry after a 429 or 529 (`durable_task/decision/mod.rs`, `attempt.rs`). A reply may be as large as the 32 MiB message ceiling.

An unknown network outcome is never retried, and missing usage is never treated as free.
Timeouts, unsupported replies and provider failures never default to success.

### Human input while a task runs

The daemon records each message before acknowledging it.
Between complete action groups, the runner reads pending input through the current run (`GET L/durable_tasks/inputs`).
The fleet's model links a message to a task with `task_input`, or starts new work with `task_start`.

The prompt tells the model to hand a message about a listed task to that task with `task_input`.
The task does the work in its own workspace and publishes it; the chat run does not.

Accepting an input saves its text and task link in the task's history before the turn leaves the queue.
A later queued run cannot repeat it, and a resumed run reloads accepted inputs past its checkpoint.
An input changes the method inside the accepted objective; it grants no new repository access and no new statements.

New work found during a task becomes another task.
An input for a different task of the same fleet is queued for that task and grants the current run nothing.

### Publishing to a pull request

The runner proposes a change; a publisher in the daemon writes it.
The publisher calls GitHub's `createCommitOnBranch` with `expectedHeadOid`, so a head a person advanced refuses the write.
The model never holds the credential that advances the branch.

| Mode | When | What the publisher may do |
|---|---|---|
| Existing pull request | The fleet's GitHub grant covers an open same-repository pull request | Append commits to that pull request's branch |
| Turn-owned branch | Otherwise | One branch and one draft pull request |

The publisher refuses fork heads, default or protected target branches, force pushes, merges and deployments.
A binding reads the pull request, its head branch and head commit, and nothing under the repository's workflows.

The fleet's write token carries `workflows: write`, so a fleet's commit may change workflow files.
GitHub runs the repository's workflows on every commit the fleet pushes, with whatever secrets those workflows load.
The owner accepts this by granting write access (M261_001), as with any person holding push access.

Changes support ordinary `100644` files; symlinks, submodule changes and other modes block publication.
Before sending, the daemon rebuilds the candidate tree from its base and compares it with the tree the runner tested.

The daemon saves each effect, its expected head and request digest before the remote call.
Only one unresolved publication may be outstanding per task.
After a lost acknowledgement, the effect is `unknown` (`UZ-DT-010`) until a read of the branch settles it; nothing resends blindly.
GitHub's `Expected branch to point to` error on `createCommitOnBranch` is definite: nothing was written. The effect is `refused`, and the task moves to the live head, as when the head moved before the call ([publish](../../rustd/crates/daemon/afd_fleet/src/durable_task/github/publish.rs)).
A timeout, a 5xx answer or any other GraphQL error stays `unknown`.

A run offered `propose_change` reads one guidance line: changes reach the pull request only through it, and `git push` is refused.
The root logs `task_publication_offered` with the task, `offered`, `target_kind` and, when withheld, `withheld_by` (`no_shell` or `api_only`).

Several tasks may share one pull request.
When another task or person advances the branch head, the daemon updates the stored head and tree without touching the checkpoint.

A run that reads the moved head mid-run stops and saves nothing, since its files still sit on the old head.
It logs `task_save_skipped` with `reason` `head_moved`.

The next run detects the moved head, checks out fresh, and restores only conversation history with a note about dropped edits.
If GitHub is unreachable during head refresh, the task stays `ready` with its stored head unchanged.

### Recovery after worker loss

A task's run saves a checkpoint of its files, Git state and covered conversation before yielding.
A replacement run restores the newest compatible checkpoint, reconciles recorded effects, then continues under a new fence.
A failed save keeps the previous checkpoint and reports a blocked handoff that names no goal call.

Every run after a task's first restores that checkpoint into a fresh sandbox; a task never takes a parked one.
The restore compares no toolbox or guest agent digest, so a runner deploy between two runs does not strand the task.
An ordinary turn's save is narrower: its scope names the toolbox and sandbox, and it lands only on that build.

The daemon settles that handoff as `prerequisite_unavailable`, and the runner's reply says the task's state could not be saved.

[`checkpoints.md`](./checkpoints.md) owns checkpoint storage, encryption and restore.

### Reading and controlling a task

A person with `fleet:read` lists the unfinished tasks (title, state, version, next dependency). One task returns its progress, statements, generation, evidence and an ETag.
A signed-in person, with `fleet:write`, pauses, resumes or cancels a task, or edits its statements, through `PATCH F/durable_tasks/{id}` under `If-Match`.

The browser sends the body's `etag`, the daemon's strong tag, because a compressing proxy may weaken the `ETag` header to `W/"…"`.

The runner-side routes live under `L/durable_tasks/`: bindings, inputs, input receipts, decisions, effects and checkpoints.
[`api_resources.md`](./api_resources.md) and `public/openapi.json` hold their request and response shapes.

The browser's `DurableTaskPanel` shows each task's statements under "What counts as done?" and lets a person edit them.
Changes publish `durable_task_changed` on the fleet's stream; the browser reads the task again, since frames carry no authority.

## Limits

A task carries no cap of its own: no deadline, running-time, run, publication or decision-call limit.
The payer's balance is the only bound on paid spend.
No fleet has a budget of its own.

A runaway task runs until the balance cannot fund its next slice.
The renewal then refuses with `UZ-RUN-012` and cancels the run and its subagents.

The task still counts what it used, for reporting: model spend, running time, runs, publications and decision calls.
A decision call counts once, on its first report.

No unfinished-task cap, per-message action cap, read-batch cap or completion-statement cap exists in code or deploy configs.

What is not built:

- The daemon rechecks GitHub waits and maintains [checkpoints](checkpoints.md#limits). These timers cannot recover abandoned input claims or confirm unknown external effects.
- A task is never too old to assign; it ends only when it is done, cancelled or its payer runs dry.
- A message cannot name a task directly; only the fleet's model links it with `task_input`.

Every task failure is a `UZ-DT-` code. The registry in `rustd/crates/foundation/af_core/src/error_code/durable_task.rs` owns each code's status and meaning, and the codes this page names stay in its prose.

## Related

- [`checkpoints.md`](./checkpoints.md): task checkpoints and restore.
- [`api_resources.md`](./api_resources.md): the task routes.
- [`billing.md`](./billing.md): how usage lines debit a wallet.
- [`observability.md`](./observability.md): `dt_transition`, `dt_decision_recorded`, `dt_decision_funding_refused` and `dt_effect_uncertain`.
- [`web_app.md`](./web_app.md): the task panel in the fleet chat.
- [`connectors.md`](./connectors.md): the GitHub write grant, narrowed to read-only on durable task runs while the daemon publisher pushes commits.
