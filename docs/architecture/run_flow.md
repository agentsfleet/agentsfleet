---
type: explanation
audience: contributor
verified: 2026-12-11
product_version: 0.110.0
executable: false
---

# Run flow: one pull request, end to end

You open a pull request (PR). A fleet replies with its number.
How did it know the number, and why didn’t its own comment start another run?

Follow [`live-connectors`](../../tests/fixtures/fleets/live-connectors.json) from the first message to the next push.

## What it is

Here the workspace has connected GitHub and installed the [GitHub App](connectors.md#github-app-from-install-to-a-routed-event) on `agentsfleet/linkwarden`.
The fleet asks for read access and subscribes to events from that repository.

| Part | Value in the fixture |
|---|---|
| First message | Subscribe to `pull_request` and `issue_comment` for the chosen repository. Reply on GitHub with the pull request number. |
| Access | The existing workspace connection lets the fleet request read access to this repository. |
| Trigger it adds | Kind `app_event`, source `github`, events `pull_request` and `issue_comment` |
| What it pins | Reply where the request came from and avoid responding to the fleet’s own replies. |
| What a run proves | Opening a PR wakes the fleet once. Its reply appears on the PR and names the number. |

## Why it exists

A webhook can reach the daemon without producing a comment. Trace the event through three steps.

1. Did the event match a fleet?
2. Did the [runner](runner_execution.md) finish?
3. Did the [reply](data_flow.md#outbound-deliveries) reach GitHub?

The acceptance suite checks this path with a real GitHub event.

## How it behaves

### 1. The first message shapes the fleet

```text
Person            agentsfleetd                    Runner (model)
  |-- first message -->|                                |
  |                    | fleet + thread + turn 1        |
  |                    |-- run 1 ---------------------->|
  |                    |<-- request_access github ------| scope: linkwarden, read
  |                    | card approved by connection:github
  |                    | grant approved                 |
  |                    |                                | run 1 ends waiting
  |                    | answer turn (continuation)     |
  |                    |-- run 2 ---------------------->|
  |                    |<-- trigger_add app_event ------| PR + issue comments
  |                    |<-- memory_store core ----------| "say its number"
  |<-- answer ---------| turn settles processed         |
```

1. The person sends the first message on **New fleet**. One transaction writes the fleet, its thread and turn 1 ([create and recovery](data_flow.md#create-and-recovery)).
2. The first run calls `request_access` for `github`. It names the repository and asks for read access.
3. The daemon saves an [access card](user_flow.md#access) and marks the turn `waiting`.
4. A person started the turn and nobody revoked the grant. The workspace connection approves the request.
5. The daemon starts a new turn with the grant. The fleet adds an `app_event` trigger and saves its reply instructions in pinned memory.

The [trigger](user_flow.md#wakes-on) names `repositories: ["agentsfleet/linkwarden"]` and `events: ["pull_request", "issue_comment"]`.
Without a GitHub connection, `trigger_add` refuses the request.

### 2. A pull request opens

A person opens a PR on `agentsfleet/linkwarden`, and GitHub posts the signed event to `POST /v1/ingress/github`.

1. The daemon checks the body against `github-app.webhook_secret` before reading any field.
2. It maps `installation.id` to the workspace through `connector.installs`.
3. It builds a [`PullRequestDigest`](../../rustd/crates/daemon/afd_api_wire/src/ingress/mod.rs). This summary includes the repository, PR number, action and commit.
4. It finds the active fleets whose `app_event` row names the repository and admits the event. `live-connectors` matches.
5. It writes one queued turn per matching fleet, keyed `{fleet}:github:{event_id}`, then answers 202 `{matched, enqueued}`.

The daemon records `github-app` as the sender. For `pull_request` and `issue_comment`, it sets `reply_provider` to `github`.
The `reply_address` holds `repository`, `number` and `installation_id`.

`GitHubPoster` uses that address to post the final answer as a comment.
It adds a hidden marker for the turn. When GitHub sends the bot’s comment back, the daemon drops the echo and records `connector_self_loop_dropped`.

The subscription covers every `pull_request` action. The daemon filters events on the fleet’s own repair branch to avoid a loop.

### 3. One run, end to end

```text
GitHub                  agentsfleetd                          agentsfleet-runner
  | PR opened              |                                       |
  |-- signed POST -------->| check signature, route to live-connectors |
  |<-- 202 ----------------| queued turn + wake                    |
  |                        | assign: fence + 1, turn received,     |
  |                        | balance, grants -> policy:            |
  |                        |   repository read access for          |
  |                        |   agentsfleet/linkwarden              |
  |                        |-- Down::Run {digest, policy} -------->|
  |                        |                                       | sandbox; clone linkwarden
  |                        |                                       | from the host side
  |                        |<-- memory window ---------------------|
  |                        |                                       | prompt: identity and harness facts
  |                        |                                       |  + guidance for offered tools
  |                        |                                       |  + pinned memory
  |                        |                                       | user turn: digest JSON
  |                        |<-- activity frames -------------------| model answers with
  |                        |                                       | the PR's number
  |                        |<-- report ----------------------------|
  |                        | settle processed, answer saved,       |
  |                        | reply queued for GitHub               |
```

The [daemon](data_flow.md#assignment-and-the-fence) reads the fleet’s grants and builds an `ExecutionPolicy`.
Its `RepositoryBinding` tells the runner which repository the fleet can read.

The runner clones the repository into the workspace from outside the sandbox. The clone token stays outside.
The fleet’s network settings still apply to requests from its tools.

The prompt starts with the fleet’s identity and fixed instructions.
The runner adds guidance for the available tools and the fleet’s pinned memory. A child sees guidance only for its own tools.

The runner checks saved summaries against the fixed part of the prompt.
Changing the available tools leaves that part intact. See [how the runner builds a prompt](capabilities.md).

The runner labels the first message as a webhook delivery.
The event summary has no `message` field, so the runner passes the summary as JSON.
The daemon saves the sender and event type so later requests keep that label.

The summary already contains `number`. The model can answer without fetching the pull request again.

The daemon marks the turn `processed` and queues the comment for GitHub.
The reply also appears in the fleet’s chat. The dashboard receives `turn_complete` when the turn ends.

### 4. What the run may do

| Request | Outcome |
|---|---|
| HTTPS request to `api.github.com` | **Packages** includes this host in `PACKAGE_MANAGER_DOMAINS`. **Allow all** also admits it. Under **Restrict**, check `network_policy.allow`. |
| Request to an unlisted host when `http_egress = restricted` | Refused with `[host_not_allowed]` before it leaves the runner |
| Plain `http://` or private/loopback IP | Refused with `[https_required]` or `[blocked_address]` before transport |

Reaching the host is only the first check.
The runner requests a token at `POST /v1/runners/me/credentials/mint` with its current `fencing_token`.
If another runner has taken over, the daemon returns HTTP 409 with `UZ-RUN-005`.

GitHub checks the [token’s permissions](connectors.md#github-app-from-install-to-a-routed-event) for each request.
Permission to read a pull request does not imply permission to submit a review.
The daemon delivers the fleet’s final comment separately.

For write access, `RepositoryBinding.repair_branch` names the branch the runner shows under `## Trusted repair context`.
See [network access](runner_execution.md#network-egress) for the controls on outgoing requests.

### 5. Zero-token sleep, reactive waits, and async subagents

A build can take ten minutes. The model doesn’t need to spend those ten minutes asking whether it finished.

**Wait for a timer.** The `schedule` tool calls `POST /v1/runners/me/runs/{run_id}/timers`.
The daemon saves the timer in `thread.timers`.

A one-time delay ends the turn by default. A recurring schedule normally lets the turn continue.
The caller can override either choice with `yield_turn`.

When the tool returns `ToolOutput::yield_turn`, the loop returns `Ending::Sleeping` and releases the runner slot.
At `fire_at`, `TimerDispatcher` queues a `timer_fire` turn.
If a matching message arrives first, `admit_one.sql` cancels the timer in the same transaction.

**Wait for a command.** A live run can wait for a background process without calling the model.
For a process that keeps the run open, `EventWait` listens for progress, an exit, a new message or cancellation.

Look for `ProcessEvent::StillRunning`, `ProcessEvent::Exited`, `Down::InboxReady` or `Down::Cancel` in the code.
The runner still holds the run during this wait.

**Read several files.** `guffbolt::drive` can run up to eight consecutive read-only calls together.
The results keep their original order. Calls that change state run one at a time.

The read-only group includes `file_read`, `find`, `ls`, `grep`, `web_search` and the `list` and `status` actions of `manage_process`.

**Check a longer task.** A durable task checks for new input after each step.
It asks `assess_durable_task` to judge progress when the model answers, yields or reaches the end of its allotted work.

**Hand work to a child.** A parent calls `invoke_subagent` and receives a `conversation_id` immediately.
The daemon gives the child a separate queue in `exec.lanes`. The parent can now end its turn.

When the child finishes, asks a question or fails to start, the daemon queues a `subagent_msg` in the parent’s `exec.inbox`.
Look for `[Source: subagent]` and any file changes the child chose to `share`.
The same transaction cancels matching sleep timers.

The parent and children share one wallet.
If the balance runs out, the daemon sends `Down::Cancel` to the parent and every active descendant.

### 6. The next push

When someone pushes to an open PR, GitHub sends a `pull_request` event with action `synchronize`. The event creates a separate turn.

| If the fleet's run is | The new turn |
|---|---|
| Idle | Starts a run of its own |
| Live | Queues, then runs on its own once the live run reports |

An eligible chat message can reach a run in progress.
A GitHub event always gets its own turn. See [the input selection rules](../../rustd/crates/daemon/afd_fleet/src/run/sql/run/assign_inputs.sql).

The scheduler prefers the last runner when possible.
A runner that [kept the sandbox](runner_fleet.md#capacity-and-parked-sandboxes) checks this fleet first. Other runners skip the fleet while that reservation lasts.

| Carried to the next run | Not carried |
|---|---|
| Fleet memory: up to 256 KiB, with every `core` entry first ([memory](memory.md)) | The previous run's answer, for an event-triggered run |
| The parked sandbox, while its park lasts and its key matches | A sandbox whose park ended |

A chat run receives the thread’s completed turns and their tool calls.
A run that starts from a GitHub event does not receive that history.

## Limits

- A `workflow_run` event has no automatic reply destination. Pull requests and issue comments can receive a reply on GitHub.
- Network access alone cannot authorize a review. Check the GitHub token and the destination for the reply.
- GitHub never redelivers a failed event on its own. An event lost before its turn commits wakes nothing ([connectors](connectors.md#limits)).
- Renaming the repository stops routing until the fleet's row names the new name.
- If a runner stops, the replacement starts from the last [checkpoint](checkpoints.md). Later actions can repeat.
- The [runner host](runner_execution.md) sets the sandbox size. An individual run cannot override it.

## Related pages

- [Fleets](user_flow.md): access, triggers and talking to a fleet.
- [Data flow](data_flow.md): intake, assignment, reports and deliveries for every producer.
- [Connectors](connectors.md): the GitHub App and how a delivery finds its fleets.
- [Runner runtime](runner_execution.md): the sandbox, egress rules and repository writes.
- [Durable tasks](durable_tasks.md): work on an existing PR that continues across runs.
