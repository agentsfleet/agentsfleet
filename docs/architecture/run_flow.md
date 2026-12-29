---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# How a GitHub pull request starts a run

GitHub includes the pull request (PR) number in its webhook.
The fleet can use that number in a reply without calling GitHub again.
The daemon marks the outgoing comment so the fleet can ignore its own reply.

## What it is

The [`envoy` fixture](../../tests/fixtures/fleets/envoy.json) follows a pull request on `agentsfleet/linkwarden`.
The account owner has connected GitHub and installed the [GitHub App](apps.md#github-app-from-install-to-a-routed-event) on that repository.

| Setup | Value |
|---|---|
| First message | Subscribe to pull requests and issue comments. Reply on GitHub with the PR number. |
| Access | The fleet inherits the account's GitHub connection unless someone restricts it. |
| Trigger | Kind `app_event`, source `github`, events `pull_request` and `issue_comment` |
| Expected result | Opening a PR wakes the fleet once. Its reply appears on the PR and names the number. |

## Why it exists

A webhook can reach the daemon without producing a comment. Trace the event through three steps.

1. Did the event match a fleet?
2. Did the [runner](runner_execution.md) finish?
3. Did the [reply](data_flow.md#outbound-deliveries) reach GitHub?

The [acceptance suite](../../cli/test/acceptance/journeys/envoy-live.spec.ts) checks this path with a real GitHub event.

## How it behaves

### 1. The first message shapes the fleet

1. A person sends the first message on **New fleet**. [One transaction](data_flow.md#create-and-recovery) creates the fleet, its chat thread and the first turn.
2. The daemon includes the account's GitHub connection in the run's [access policy](user_flow.md#access).
3. The fleet calls `trigger_add` to subscribe to the repository's events.

This example needs no approval.
If someone restricted GitHub for this fleet, the fleet can [request access](../../rustd/crates/runner/afr_tools/src/verbs/access/mod.rs).
A new request pauses the turn until a person answers.

The [trigger](user_flow.md#wakes-on) names `repositories: ["agentsfleet/linkwarden"]` and `events: ["pull_request", "issue_comment"]`.
Without a GitHub connection, `trigger_add` refuses the request.

### 2. A pull request opens

A person opens a PR on `agentsfleet/linkwarden`, and GitHub posts the signed event to `POST /v1/apps/github/events`.

1. The daemon checks the body against `app-github.webhook_secret` before reading any field.
2. It [maps `installation.id` to the account](../../rustd/crates/daemon/afd_ingress/src/sql/select_install_workspace.sql) through `app.connections`.
3. It builds a [`PullRequestDigest`](../../rustd/crates/daemon/afd_api_wire/src/ingress/mod.rs). This summary includes the repository, PR number, action and commit.
4. It checks [active subscribers](../../rustd/crates/daemon/afd_ingress/src/sql/select_app_subscribers.sql) across the account's workspaces, excluding fleets restricted from GitHub. The repository and event match `envoy`'s trigger.
5. It writes one queued turn per matching fleet, keyed `{fleet}:github:{event_id}`, then answers 202 `{matched, enqueued}`.

The daemon records `github-app` as the sender. For `pull_request` and `issue_comment`, it sets `reply_provider` to `github`.
The `reply_address` holds `repository`, `number` and `installation_id`.

`GitHubPoster` uses that address to post the final answer as a comment.
It adds a hidden marker for the turn. When GitHub sends the bot’s comment back, the daemon drops the echo and records `app_self_loop_dropped`.

The subscription covers every `pull_request` action. The daemon filters events on the fleet’s own repair branch to avoid a loop.

### 3. One run, end to end

```text
GitHub                  agentsfleetd                          agentsfleet-runner
  | PR opened              |                                       |
  |-- signed POST -------->| check signature, route to envoy       |
  |<-- 202 ----------------| queued turn + wake                    |
  |                        | check balance and access policy       |
  |                        |-- Down::Run {digest, policy} -------->|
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

The [daemon](data_flow.md#assignment-and-the-fence) builds an `ExecutionPolicy` from the account's connections, workspace settings and fleet restrictions.
A trigger selects events. Checkout settings independently control which repositories the runner copies into the sandbox.

For a configured checkout, the runner uses `RepositoryBinding` and keeps the clone token outside the sandbox.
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
| HTTPS request to `api.github.com` | **Public internet** (on for new fleets) admits public HTTPS hosts; **Packages** includes `api.github.com` in `PACKAGE_MANAGER_DOMAINS`; with both off, outbound hosts are blocked. |
| Request to an unlisted host when `http_egress = restricted` | Refused with `[host_not_allowed]` before it leaves the runner |
| Plain `http://` or private/loopback IP | Refused with `[https_required]` or `[blocked_address]` before transport |

Reaching the host is only the first check.
The runner requests a token at `POST /v1/runners/me/credentials/mint` with its current `fencing_token`.
If another runner has taken over, the daemon returns HTTP 409 with `UZ-RUN-005`.

GitHub checks the [token’s permissions](apps.md#github-app-from-install-to-a-routed-event) for each request.
Permission to read a pull request does not imply permission to submit a review.
The daemon delivers the fleet’s final comment separately.

### 5. What happens while a fleet waits

For a delay or recurring schedule, the fleet calls `schedule`.
The runner sends the request to `POST /v1/runners/me/runs/{run_id}/timers`.
The daemon saves the timer in `loops.timers`.

A one-time wait yields the turn with `Ending::Sleeping` and frees the worker.
The waiting fleet makes no model calls.
When `fire_at` arrives, `TimerDispatcher` queues a `cron` turn unless an earlier [matching message](thread_model.md#loopstimers) cancelled the timer.

A parent can also call `invoke_subagent` and wait for the child.
The daemon creates a separate thread and returns `conversation_id` immediately.
The child can run and spend tokens while the parent sleeps.

If the child finishes, asks a question or fails to start, the daemon queues a `subagent_msg` turn for the parent.
The message carries any `share` changes, and the same transaction cancels matching sleep timers.

For a platform model, the daemon checks [available credit](billing.md#when-the-balance-runs-out) after a usage report.
If the wallet cannot fund another step, the daemon sends `Down::Cancel` to the parent and all active descendants.
Runs with a self-managed key skip this balance check.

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
- GitHub never redelivers a failed event on its own. An event lost before its turn commits wakes nothing ([apps](apps.md#limits)).
- Renaming the repository stops routing until the fleet's row names the new name.
- If a runner stops, the replacement starts from the last [checkpoint](checkpoints.md). Later actions can repeat.
- The [runner host](runner_execution.md) sets the sandbox size. An individual run cannot override it.

## Related pages

- [Fleets](user_flow.md): access, triggers and talking to a fleet.
- [Data flow](data_flow.md): intake, assignment, reports and deliveries for every producer.
- [Apps](apps.md): the GitHub App and how a delivery finds its fleets.
- [Runner runtime](runner_execution.md): the sandbox, egress rules and repository writes.
- [Durable tasks](durable_tasks.md): work on an existing PR that continues across runs.
