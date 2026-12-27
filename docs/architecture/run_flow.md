---
type: explanation
audience: contributor
verified: 2026-12-27
executable: false
---

# Run flow: a pull request and its reply

Open a pull request (PR) on `agentsfleet/linkwarden`. The [`envoy` fixture](../../tests/fixtures/fleets/envoy.json) should reply once on that PR with its number.

## What it is

The [live test](../../cli/test/acceptance/journeys/envoy-live.spec.ts) starts with a GitHub App installation connected to the account.
Its first message tells `envoy` which repository to watch.

| Check | Expected result |
|---|---|
| Access | GitHub is available on the first turn. No access card is pending. |
| Subscription | One `app_event` trigger for `github` with `pull_request` and `issue_comment` on `agentsfleet/linkwarden` |
| Delivery | The PR creates one turn. The comment names the PR and carries the turn marker. |
| Echo | GitHub sends the comment back. The fleet stays idle. |

## Why it exists

A successful webhook response confirms receipt. To find a missing comment, check the subscription, the turn and the outbound delivery separately.

## How it behaves

### 1. The first message shapes the fleet

The daemon [creates the fleet, chat thread and first turn together](data_flow.md#create-and-recovery).
The runner can call `trigger_add` immediately. The [subscription](user_flow.md#wakes-on) selects events for this fleet.

The GitHub installation determines which repositories the app can access.
A [fleet restriction](user_flow.md#access) blocks delivery even if the trigger still exists.

### 2. A pull request opens

GitHub posts to `POST /v1/apps/github/events`.
The daemon checks the signature against the raw body before reading event fields.

1. Look up `installation.id` in [`app.connections`](../../rustd/crates/daemon/afd_ingress/src/sql/select_install_workspace.sql) to find the account.
2. Find [active subscribers](../../rustd/crates/daemon/afd_ingress/src/sql/select_app_subscribers.sql) across its workspaces. Filter by provider, repository, event and restrictions.
3. Queue a turn for each match. The HTTP 202 response reports `matched` and `enqueued` separately.

For `pull_request` and `issue_comment`, the daemon saves `github-app` as the actor and `github` as the reply provider.
The reply address includes `repository`, `number` and `installation_id`.

### 3. One run, end to end

```text
GitHub                agentsfleetd                         Runner
  |--- signed event ---->|                                    |
  |<-- 202 --------------| save turn and signal ready work    |
  |                      |--- Down::Run (digest, policy) ---->|
  |                      |<-- activity and final report ------|
  |                      | save answer and queue delivery     |
  |<-- PR comment -------|                                    |
  |--- issue_comment --->| recognize own reply and stop       |
```

The [event digest](../../rustd/crates/daemon/afd_api_wire/src/ingress/mod.rs) already includes the PR number.
The model can answer without fetching the PR. The daemon saves the answer and queues the [outbound delivery](data_flow.md#outbound-deliveries) together.

`GitHubPoster` adds a hidden turn marker to the comment. The daemon drops the returning bot comment and records `app_self_loop_dropped`.

### 4. What the run may do

Tool requests use the runner's [network rules](runner_execution.md#network-egress) and the [installation's permissions](apps.md#github-app-from-install-to-a-routed-event).
The daemon delivers the final comment separately.

| Failure | What to check |
|---|---|
| `[host_not_allowed]` | Check the fleet's internet and package settings for the requested host. |
| `[https_required]` or `[blocked_address]` | Use an HTTPS URL on a public address. |
| HTTP 409 `UZ-RUN-005` during token minting | Check [assignment](data_flow.md#assignment-and-the-fence). The previous runner no longer owns the turn. |

### 5. What happens while a fleet waits

The webhook turn can finish before GitHub receives the comment.
If chat shows the answer, check `loops.done_app_turns` for delivery status before replaying the event.

### 6. The next push

GitHub sends another `pull_request` event with action `synchronize`.
It gets its own turn and queues behind any current run on the same lane.
Only [eligible inputs](../../rustd/crates/daemon/afd_fleet/src/run/sql/run/assign_inputs.sql) can join a running chat.

An event run gets the new digest and [fleet memory](memory.md). It does not replay chat history.
The scheduler can reuse a [parked sandbox](runner_fleet.md#capacity-and-parked-sandboxes) while its reservation and key still match.

## Limits

- `workflow_run` lacks a GitHub reply destination. Check the event type before looking for a comment.
- After a repository rename, update the trigger to match the new name.
- GitHub does not retry a failed delivery on its own. Check that the daemon saved the turn before requesting redelivery.
- A replacement runner may repeat actions after its last [checkpoint](checkpoints.md).

## Related pages

- [App installation and event routing](apps.md#github-app-from-install-to-a-routed-event)
- [Publishing a change to a pull request](durable_tasks.md#publishing-to-a-pull-request)
- [Subagent messages](thread_model.md#loopssubagent_roles-and-cross-turn-subagents) and [timers](thread_model.md#loopstimers)
