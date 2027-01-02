---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# How a durable task continues across runs

Ask a fleet to fix the null-cart error until the checks on pull request (PR) 88 pass.
The task can wait for GitHub, resume after a failed check and keep working while you use chat.

## What it is

A durable task keeps one objective across runs.
The model turns the objective into questions.
For example, “Did all checks pass?”

A separate decision model evaluates the answers as work progresses.

Each attempt starts with a continuation turn, a request to take the next step on the task.
The fleet keeps its chat, memory, access grants and triggers.
You can ask for an update in chat while the repair runs in its own queue, or lane.

| Fact | Value | Source |
|---|---|---|
| Who starts a task | The fleet's own model, with `task_start`, from a person's message, a task stop report, or an automated event (`webhook`, `webhook_app`, `schedule_fire`, `timer_fire`) | `afd_fleet::durable_task::bindings` |
| Who judges it done | The daemon checks a paid goal decision against current inputs, effects, recovery and PR evidence | `afd_fleet::durable_task::report` |
| Tables | `fleet.tasks`, `fleet.task_items`, `fleet.task_inputs`, `fleet.task_commits` | `afd_db/schema` |
| Decision tables | `runner.decision_calls`, `runner.decision_payloads`, `fleet.task_assessments` | `afd_db/schema` |
| States | `ready`, `running`, `waiting`, `blocked`, `paused`, `done`, `cancelled` | `af_wire::durable_task::state` |
| Runs per fleet at once | One chat run beside one active run per durable task; each owns a `loops.threads` row | [`data_flow.md`](./data_flow.md) |
| Time per run | Time for work, then time kept for the goal check and the hand-off ([row DT05](./config_reference.md#durable-tasks-and-the-goal-check)) | `durable_task/run.rs`, `af_wire::durable_task` |
| Example fleet | [`dispatcher`](../../tests/fixtures/fleets/dispatcher.json) | prime fixture set |

```text
Fleet: Linkwarden repair
  chat row (id = fleet_id):  ordinary message ─► chat run ─► answer
  task A row (id = task_a):  repair PR X      ─► run A1 ─► wait ─► run A2 ─► done
  task B row (id = task_b):  investigate Y    ─► run B1 ─► blocked on access

Rows run beside each other; each row holds at most one active run at a time.
```

## Why it exists

The checks on PR 88 might take longer than a single run.
An ordinary chat turn ends when its run ends.
A task keeps its objective, limits and progress in Postgres so another runner can pick up the work.

A greeting, a status question or a request the fleet can answer in one turn needs no task.

## How it behaves

### How a task starts

When the model calls `task_start`, the daemon links the original turn to a task.
That link is a binding.
For PR 88, the chat run can finish as soon as it hands off the repair.

In the routes below, `L` stands for `/v1/runners/me/runs/{run_id}`.
`F` stands for `/v1/workspaces/{workspace_id}/fleets/{fleet_id}`.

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

The runner must support tasks and the run must have a decision profile to offer `task_start`, `task_input` and `task_control`.
The profile selects the model and rules that judge progress.

For a chat run with task tools, `prompt/tasks.rs` lists unfinished tasks and finished tasks with a readable checkpoint ([row FS10](./config_reference.md#files-uploads-and-saves)).
Each unfinished record includes the title, state, generation, pull request, last commit, checks, checkpoint availability and last answer.

Completed-task entries note that task files live in isolated task sandboxes rather than chat's `/workspace`.
Call `GET F/durable_tasks/{id}/files` and `GET F/durable_tasks/{id}/files/download?path=...` to inspect or download checkpoint workspace files directly.

| Tool | Request it posts | What the daemon commits |
|---|---|---|
| `task_start` | A new-work item | One item row, a `ready` task with the call's statements, and a staged continuation turn |
| `task_input` | `{durable_task_id, text}` | One fleet-written input under the task's generation, cancelling any wait and queueing its continuation |
| `task_control` | `POST L/durable_tasks/{durable_task_id}/control` with `{action}` | Transitions the fleet's task (`pause`, `resume`, or `cancel`) under the calling run's fence |

The daemon checks the source of each request before it writes anything.
The source must be the turn that started the run or a message the run took as additional input.

- A person's message, an eligible Slack mention or a task stop report (`durable_task_report`) can start work or guide an unfinished task.
- Automated events (`webhook`, `webhook_app`, `schedule_fire`, `timer_fire`) can start new work only.
  If the source cannot request the action, the daemon returns `UZ-DT-007`.
- For an automated event targeting an existing pull request (`ExistingPr`), the daemon looks for an unfinished task with that exact target.
  If it finds one on this fleet, it links the event to that task without starting a second repair.

A new task needs a valid target and at least one completion statement.
The daemon rejects the entire `task_input` text if it exceeds the size limit for a runner message.
Input and control requests must name an unfinished task on this fleet or the daemon returns `UZ-DT-001`.

Each tool call has an `operation_id`, so one message can start or guide several tasks.
A [refusal](capabilities.md#tools-that-change-the-fleet) goes back to the model, which can correct its call.

### Completion statements

The daemon stores completion statements in `fleet.tasks.questions` and their digest in `goal_hash`.
The [task query](../../rustd/crates/daemon/afd_fleet/src/durable_task/sql/read.sql) returns that hash as `goal_digest`.

The fleet’s model writes these statements in `task_start` based on the outcome the person requested.
Each holds a stable key, a yes/no question, and what counts as `true` and as `false`.

Give each statement an observable outcome, such as an expected file or a named test.
The `task_start` tool asks for a correction if both evidence descriptions are identical or the question only asks whether the task is finished.

Keys must be unique within the task.
Use ASCII letters, digits, `_`, `.` or `-`.
Question and criterion text must fit the size limit, contain no NUL byte and include more than whitespace.

The daemon rejects empty lists, duplicate keys and missing criteria.
It never invents a missing criterion.

When a person edits the statements, the task panel sends `PATCH F/durable_tasks/{id}` with `{questions, expected_generation}` and `If-Match`.
The daemon updates `questions` and `goal_hash` and increases the generation by one.
Decisions prepared against the old generation can no longer finish the task.

A stale tag returns HTTP 412 `UZ-DT-013` and a missing tag returns HTTP 428 `UZ-FLEET-003`.

### How a task runs

The runner receives a `TurnKind::Continuation` turn from `DurableTaskContinuation` with actor `durable_task:<id>`.
Each attempt gets the same time ([row DT05](./config_reference.md#durable-tasks-and-the-goal-check)), regardless of how long earlier attempts took.
The runner reserves time at the end of each attempt to check the goal, save progress and report the result.

Once that interval starts, the runner accepts no new work for the attempt.
The decision model evaluates the statements and picks a next action.
The daemon uses those answers to update the task.

Passing every statement makes the task eligible for completion regardless of the next action.
The daemon checks for unread input and unresolved effects before accepting that result.

For a task with a save, the reported checkpoint must be current and ready for this run, generation, inputs and published effects.
An API-only task with no saved state can still finish.

For a pull request, the daemon requires a current save and checks the open head with GitHub.
It reads check runs and commit statuses, including legacy checks that run alongside GitHub Actions.

Private repositories need both **Checks** and **Commit statuses** read access on the GitHub App installation.
An unreadable status prevents completion and a successful refresh of a waiting task.
[Verify the grants before rollout](../../playbooks/operations/github_app_registration/001_playbook.md#upgrade-existing-installations).

A completed check without a successful conclusion blocks the claim even when other checks are pending.
An empty list or a changed head also prevents completion. Otherwise pending checks put the task into `waiting`.

A passing set gets one more head check before settlement. This observation cannot guarantee that every required job has started.

| Next action with unmet statements | Result |
|---|---|
| `CONTINUE` or `DONE` | Ask for evidence of the missing statements, or queue a continuation when the slice ends |
| `WAIT` | Arm a wait on the bound pull request's current head and free the thread |
| `BLOCKED` | Stop with reason `goal_blocked` |

Two consecutive answers with the same unmet statements can stop the task.
The runner identifies the statements and reports its last decision call.
The daemon verifies both paid assessments from distinct action groups on the same task version before recording `goal_no_progress`.

This means the evidence fell short twice. The worker may still have made useful changes.

When the task stops, its reply gives the model's answer, the cause of the stop and `agentsfleet fleet steer`.
If a run reaches the time limit, it replies with the model's last answer followed by `"continuing"`.
If there is no answer yet, it replies with `"continuing"` alone.

Each stop creates one `durable_task_report` turn with key `<task_id>:<generation>` so chat reports the outcome once.
The daemon blocks a task as `completion_unverified` if the run fails before reporting or supplies an unusable decision.
When the daemon needs a next action, it rejects unknown choices and missing or non-finite numbers.

To diagnose a blocked task, read `failure_detail` in the report.
The task message repeats the runner's reason and explains how to resume.
See [the runner's stop reasons](../../rustd/crates/runner/afr_agent/src/loop/stopped.rs) for failures during the task loop.

A run that a person stops blocks the task as `run_stopped`, and the message says someone stopped it.

History turns carry `durable_task_id` and `durable_task_title`.
Each update stays in the conversation with its task name and any progress for that run.
In Summary, **Latest update** jumps to the most recent loaded reply for that task.

If unread input arrives as a run finishes, the daemon returns the task to `ready` and queues another attempt instead of blocking it.

While a task waits for GitHub, its lane has no active run.
The fleet’s chat stays available.
The task saves the commit and each app’s latest check runs in `fleet.tasks.wait_state`.

A single failure wakes the task immediately.
If a check passes, the task waits for the rest to finish.
If all checks have already finished, the task continues immediately.

A completion event without individual check details can also wake the task.
GitHub events must match the installation, repository and commit the task watches.
The daemon uses a fingerprint of the event body to ignore repeat deliveries (`afd_fleet/src/durable_task/waits/wake.rs`).

The daemon checks the head again after saving the wait, then rechecks GitHub at [growing intervals](./config_reference.md#durable-tasks-and-the-goal-check).
It clears the wait if the pull request closes or the head changes.
A person can also send new instructions in chat, which the fleet can pass through `task_input` to end the wait.

Each attempt uses the grants in effect when the daemon assigns it.
If someone grants or revokes access during a wait, the change applies to the next run.
A message or late event cannot reopen a `done` or `cancelled` task.

### Goal evaluation

The decision model judges progress toward the goal and suggests a next step.
It cannot start tasks, link messages to them or grant access.
An ordinary chat message needs no decision call.

| Primitive | Meaning | Use in the goal check |
|---|---|---|
| Noul | Probability, 0 to 1, that a yes/no statement is true | One per completion statement |
| Choice | The picked option with per-option probabilities and a confidence | The next action: `CONTINUE`, `WAIT`, `DONE` or `BLOCKED` |

A Noul near 0.5 means the model is uncertain.
The daemon builds the request from the task's statements, the task state and a `next_action` question for the target (`durable_task/decision/compile.rs`).
It also includes the part of the person's message that describes the objective.

The runner first prepares the cumulative action history for the run since its start.
If that payload exceeds `input_max_bytes`, or matches a size already refused in this run, the runner summarizes locally without calling the daemon.
Otherwise, the runner sends the raw evidence first.

If the daemon returns `UZ-REQ-002` or the provider returns HTTP 400, the runner falls back to one summary.

The summary may use the model's whole output limit and the run's remaining time.
If that time ends first, the task's message says the summary was not ready in time.
If the summary is cut off, the runner asks for it once more.

If the summary is cut off again, empty or still too large, no goal check runs.
The task then blocks, and its message says the summary was cut off or that the work could not be summarized.

If the account’s wallet cannot cover the goal check, the daemon refuses it with `UZ-RUN-012`.
The task blocks, and its message says the workspace is out of credit.

The summary cannot prove that GitHub accepted a change or that the branch still points to the expected commit.
The daemon verifies each goal report against the recorded call and the thresholds from that call's profile (`decision/authorize.rs`).

`GoalDecisionPolicy` stores the thresholds as integer basis points under question revision `dt-goal-v1`.
One basis point is 0.01 percentage points.

When the daemon [issues a run](../../rustd/crates/daemon/afd_fleet/src/run/decision.rs), it sets the minimum for each statement to 8,000 basis points (80 percent).
This applies to every user, even when the runner's catalogue profile specifies a higher or lower value.
Earlier runs keep their recorded thresholds.

- Every statement must reach `statement_min_bps` for the task to finish.
- A valid next action needs a finite probability and confidence.
  The profile stores `continue_action` and `wait`, but the shared [goal rule](../../rustd/crates/protocol/af_wire/src/decision/goal.rs) follows the explicit choice without applying those cutoffs.

The daemon refuses an ambiguous report with `UZ-DT-007`.
Each accepted assessment records the paid decision ID, task generation, goal hash, save, input and effect positions and outcome in `fleet.task_assessments`.
That insert and the state change commit together.

Deleting a task erases its assessment history. The history does not extend checkpoint retention.

### Decision profiles

A decision profile specifies the provider, model, endpoint, reference to a vault key, rates, thresholds and input limit.
The model catalogue stores reviewed versions in `model.decision_revisions`.
An operator sets `decision_model_id` in each runner's assigned policy.

Each call asks for the model identifier of the assigned catalogue entry, and the answer counts whatever model name it came under.
The call's receipt keeps the name the provider reported.

```text
operator PATCH /v1/admin/runners/{id} {assigned_policy.decision_model_id}
        ─► heartbeat ─► run issue sets the statement cutoff to 80 percent
        ─► loops.runs.decision_snapshot records the effective profile
        ─► each goal call uses that snapshot
```

Each run keeps the profile it received at assignment, even if an operator edits the profile during a call.
A runner offers no task tools if the profile is missing or the runner cannot use it.
A replacement runner can use another profile while keeping the task's objective, history and limits.

A profile with an unknown field fails every read on that build.
The daemon refuses the assignment with reason `profile` and logs the error once per revision.
The runner stays connected.

Admin catalogue lists and updates that read that profile also fail.

Use the [models playbook](../../playbooks/operations/models/001_playbook.md#replace-the-decision-model) to replace a profile.

`DecisionClient` is the sole implementation of `DecisionEvaluator` in `af_providers`.
Its adapters support TypeSafe, OpenAI, Perplexity and Cloudflare.

The daemon reads the `decision-<api>` key from the system workspace vault that `PLATFORM_ADMIN_WORKSPACE_ID` selects.
It never falls back to a tenant key or runner environment variable.
The key stays out of the sandbox, conversation and checkpoints.

### Paying for a decision call

Before a goal call, `Accounts::estimate_on` estimates the cost of the next coding step.
`LedgerBiller::check` checks whether the account can cover that amount.

Each provider call creates one `decision` usage line under the issuing run's work ID at the decision model's rates.
A receipt can arrive directly or in the final report, and the daemon charges it only once.

[Rows DT01 to DT03](./config_reference.md#durable-tasks-and-the-goal-check) give the time for one call, how often one goal check is sent, and its total time.
A check is sent again after HTTP 408, 429, 5xx, or a transport failure before a complete reply arrives.
The runner and the daemon read `DECISION_SENDS` and `DECISION_TIME` from `af_wire::durable_task`.

The reply can be up to 32 MiB.

The daemon skips retries on timeouts and other unknown outcomes where the provider may still be processing the request.
Missing usage never implies a free call.
Timeouts, unsupported replies and provider failures cannot count as success.

### Human input while a task runs

Suppose you send “Run the cart tests locally first” while PR 88 waits for checks.
Choose **Reply to task** in the conversation or Summary to quote the task name and ID in one message.
Sending clears the quote, and canceling it keeps your draft.

The daemon records the message for the fleet before acknowledging it.
The fleet's model decides whether to call `task_input` with that ID and the new instructions.
A chat receipt confirms the fleet received the message.

Only a successful `task_input` confirms the task received input.

The task works in its own workspace and publishes its own changes.
Between groups of actions, the runner reads pending input through `GET L/durable_tasks/inputs`.
New input can change how the task works within its objective without changing its completion statements or repository permissions.

The daemon saves the text and task link in history before the turn leaves the queue.
This prevents a later queued run from repeating the input.
A resumed run reads accepted instructions that arrived after its last checkpoint.

The fleet can start separate work with `task_start`.
If a message concerns another task on the same fleet, that task receives the input.
The current run gains no permissions from it.

### Publishing to a pull request

For PR 88, the runner proposes a change with `propose_change`.
The publisher in the daemon holds the credential and calls GitHub's `createCommitOnBranch`.
It supplies the commit it expects in `expectedHeadOid`, so GitHub can refuse the write if someone else pushed first.

| Mode | When | What the publisher may do |
|---|---|---|
| Existing pull request | The fleet's GitHub grant covers an open same-repository pull request | Append commits to that pull request's branch |
| Turn-owned branch | Otherwise | One branch and one draft pull request |

The publisher refuses changes to fork heads, default branches and protected target branches.
It also refuses force pushes, merges and deployments.
When linking a task to a pull request, the daemon reads the request, branch and latest commit without inspecting workflow files.

**Granting write access also allows changes to GitHub workflows.**
The fleet's write token includes `workflows: write` when the account allows it.
Without it, the daemon refuses a change to a workflow file before sending anything, and says how to allow it.
GitHub runs the repository's workflows on commits the fleet pushes, with any secrets those workflows load.

The repository owner accepts that risk by granting write access, just as for a person with push access.

Only ordinary files with mode `100644` can change.
Symlinks, submodule changes and other file modes block publication, and the refusal names the file.
Before sending, the daemon rebuilds the proposed file tree from its base and compares it with the tree the runner tested.

No count of files or folder depth limits a change.
Its files travel in one runner message of at most 32 MiB, and encoding makes them a third longer.

The runner reads the change with the sandbox's own `git`, once before the validation command and once after it.
Both readings must match.

The fleet controls everything in its checkout, so `git` opens a scratch repository beside it instead.
No setting, hook or filter from the checkout runs.
The files and trees it writes stay in the checkout's own objects, so the next publication has the last one to compare with.

- The repository's `.gitattributes` decide line ends, for edited files only.
- An ignored file is published only once the fleet stages it.
- A sparse checkout is refused, because its missing files would read as deletions.

The validation command may run for the working time its run has left.
After that, the run still has the time kept for its goal check and its hand-off.
A failed command returns the start and the end of its output, up to 40,000 bytes, with the cut marked.

The daemon records the planned write, called an effect, before contacting GitHub.
It saves the expected commit and a fingerprint of the request.
A task can have only one unresolved publication at a time.

- If GitHub reports `Expected branch to point to` on `createCommitOnBranch`, the [publisher](../../rustd/crates/daemon/afd_fleet/src/durable_task/github/publish.rs) knows the write failed.
  It marks the effect `refused` and updates the task to the live head, just as if it had detected the change before sending.
- If GitHub answers the write with any other error, it wrote nothing.
  The effect is `refused`, the fleet reads GitHub's own words, and it can publish again.
- A lost acknowledgement, timeout or HTTP 5xx response leaves the effect `unknown` (`UZ-DT-010`).
  So does GitHub's "Something went wrong", which says that GitHub does not know either.
  The daemon must read the branch to find out what happened before it can safely retry.

To settle an `unknown` effect, the daemon reads the branch back to the commit the change was written on, however many commits followed.

The daemon has 90 seconds to rebuild a change and 90 more to write it (`PUBLICATION_TIME`).
A write may outlast the runner heartbeat it started under, but not the task's own end.

The daemon reads each folder the change touches once and sends text files in one request.
GitHub allows 80 requests a minute that create content, and each file that is not text needs one.

When the runner offers `propose_change`, its instructions tell the model to use that tool for publication.
The runner refuses `git push`.
The main run logs `task_publication_offered` with the task, `offered` and `target_kind`.

If the tool is unavailable, `withheld_by` identifies the reason as `no_shell` or `api_only`.

Several tasks can work on one pull request.
When a person or another task advances the branch, the daemon updates the stored head and file tree without changing the checkpoint.

If GitHub is unreachable during this refresh, the task stays `ready` and keeps the stored head.
The daemon asks again after two seconds, doubling the wait to a minute, until GitHub answers.

If GitHub says the repository or pull request is gone (404, 410 or 451), the task is `blocked`.
Its report says what to check before resuming it.
The daemon follows a renamed repository on GitHub's own host.

A run that detects a new head stops without saving because it based its edits on the previous commit.
It logs `task_save_skipped` with `reason` set to `head_moved`.
The next run checks out the new head and restores only conversation history, with a note about the edits it dropped.

### Recovery after worker loss

Before handing off work, the runner saves a checkpoint containing files, Git state and the conversation so far.
A replacement run restores the newest compatible checkpoint and checks what happened to recorded writes.
It continues with a new ownership token, or fence, that prevents the old runner from writing.

If the save fails, the previous checkpoint remains available.
The runner reports that it could not save the task's state and sends a blocked report without a goal call.
The daemon records `prerequisite_unavailable` for that handoff.

Every later task run restores into a fresh sandbox.
The runner never reuses a parked sandbox for a task.
It skips comparisons of the toolbox and guest agent versions so a runner update need not interrupt the repair.

An ordinary turn can restore only on the matching toolbox and sandbox build.
See [checkpoints](./checkpoints.md) for storage, encryption and restore details.

### Reading and controlling a task

With `fleet:read`, you can list unfinished tasks with each title, state, version and next dependency.
Open PR 88's task to see progress, completion statements, generation, evidence and the version tag (`ETag`).

A signed-in person with `fleet:write` can use the task panel to take control.

- Select **Pause** to interrupt active work.
- On a paused or blocked task, select **Resume** to continue or **Cancel** to end the task permanently.
- Edit the statements under **What counts as done?** to change the completion rules.

The browser sends `PATCH F/durable_tasks/{id}` with `If-Match` for these changes.
It uses the strong `etag` value from the response body because a proxy that compresses responses can weaken the `ETag` header to `W/"…"`.

A change sends `durable_task_changed` on the fleet's stream.
The browser fetches the task again for `DurableTaskPanel` because the notification alone cannot establish its current state.

The runner uses `L/durable_tasks/` for bindings, inputs, input receipts, decisions, effects and checkpoints.
[API resources](./api_resources.md) and `public/openapi.json` describe the requests and responses.

## Limits

[Row DT05](./config_reference.md#durable-tasks-and-the-goal-check) limits the time of each attempt.
A task has no deadline or limit on total running time, runs, publications or decision calls.
Fleets share the [account wallet](./billing.md#how-a-run-is-charged).

For a platform key, a usage report can leave too little credit for the next step.
The daemon then returns `UZ-RUN-012` for `Up::UsageReport` and sends `Down::Cancel`.
The daemon cancels the run and its subagents.

For reporting, the task tracks model spending, running time, runs, publications and decision calls.
A decision call counts once, on its first report.

- Neither the code nor deployment settings cap unfinished tasks, actions per message, read batch sizes or completion statements.
- Timers recheck GitHub waits and maintain [checkpoints](checkpoints.md#limits).
  They cannot recover abandoned input claims or establish whether an unconfirmed external write succeeded.
- Age alone never prevents the scheduler from assigning a task.
  Work can continue until the task finishes, someone cancels it or the payer runs out of funds.
- Sending a message cannot directly assign it to a task.
  The fleet's model makes that link with `task_input`.

The registry in `rustd/crates/foundation/af_core/src/error_code/durable_task.rs` defines each `UZ-DT-` code and its HTTP status.
Related APIs can also return fleet, request and runner errors.

## Related

- [Architecture index](./README.md)
- [Saving and restoring task checkpoints](./checkpoints.md)
- [Task routes](./api_resources.md)
- [How usage affects a wallet](./billing.md)
- [Monitoring task events](./observability.md) with `dt_transition`, `dt_decision_recorded`, `dt_decision_funding_refused` and `dt_effect_uncertain`
- [The task panel in fleet chat](./web_app.md)
- [GitHub grants](./apps.md) and why durable task runs get read-only access while the daemon publishes commits
