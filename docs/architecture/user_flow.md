---
type: explanation
audience: contributor
verified: 2026-12-27
executable: false
---

# User flow: what a fleet is and how it starts

A fleet is a long-lived agent in one workspace. Its first message creates the fleet, its chat thread and its first turn.
[Trace a GitHub reply](run_flow.md) or [create your first fleet](https://docs.agentsfleet.net/quickstart).

## What it is

Every workspace member can see the fleet.
A chat, a timer or an event can start work after the browser closes.
The [account balance](billing.md) limits spending across fleets.

### What a fleet is made of

| Part | Where it lives | Who sets it |
|---|---|---|
| Name | `fleet.fleets.name`, unique in the workspace | The create body, else `fleet-` and the last 12 hex digits of its ID; a person can rename it |
| Model | `fleet.fleets.tenant_model_id` | The create body, else the account's selected model; a person changes it ([models](models.md)) |
| Chat lane | `loops.threads`, keyed by fleet ID | Written with the fleet; every message, delivery and schedule fire is a turn on it ([thread model](thread_model.md)) |
| Pinned memory | `memory.entries`, category `core` | The fleet, with `memory_store`, when a person asks, as for "Always link the evidence"; every later prompt carries it ([memory](memory.md)) |
| Access restrictions | `fleet.access_restrictions` | Empty by default. Each row blocks one app, host-bound secret or remote server ([Access](#access)) |
| Repositories | `fleet.repositories` | Checkout list and base branches ([Access](#access)) |
| Triggers | `fleet.triggers` | The fleet, with `trigger_add`; a person can remove them (see [Wakes on](#wakes-on)) |
| Schedules | `fleet.schedules` and `loops.timers` | A person can create a schedule. The fleet can set its own timer with `schedule` ([schedules](data_flow.md#schedules)) |
| Network | `fleet.fleets.http_egress` and `package_domains` | New fleets start with **Public internet** on (`public`). A person or an API key with `fleet:write` can turn it off, or allow only **Packages**. See [network access](runner_execution.md#network-egress). |

## Why it exists

A fleet can remember “watch this repository” across runs.
Each run still needs [permission](capabilities.md) to call GitHub.

## How it behaves

### Starting a fleet

Choose [**New fleet**](web_app.md#new-fleet) or run `agentsfleet fleet create`. Both send `POST /v1/workspaces/{workspace_id}/fleets`.

If the connection drops, see [how to retry without creating two fleets](data_flow.md#create-and-recovery).
The [command-line guide](https://docs.agentsfleet.net/cli/flags) lists the flags.

### Access

The daemon [builds a policy](capabilities.md#the-runs-policy) for each run.
It starts with the resources below and removes anything restricted on this fleet.

| Resource | Who shares it |
|---|---|
| Connected app or enabled Model Context Protocol (MCP) server | Fleets across the [account](apps.md) |
| Secret bound to a host | Fleets in the workspace that holds the secret |
| Repository checkout | The configured fleet. A checkout does not expand the GitHub installation's permissions. |

The prompt lists available sign-ins and servers under **Workspace apps**. It omits secret values.

Use **Can access → Restrict** or `agentsfleet fleet access restrict` to block a resource on one fleet.
The next run and token request see the restriction. A running process can still hold a token it received earlier.

The [`smith` fixture](../../tests/fixtures/fleets/smith.json) exercises both inherited and restricted access to `sandbox-secret`.
[`request_access`](../../rustd/crates/daemon/afd_fleet/src/run/access/mod.rs) checks the named resource before opening a card.

| Resource state | Result |
|---|---|
| Available | Return `Covered` and continue. |
| Missing, disconnected or missing a required host | Refuse the request. Connect the app or fix the secret first. |
| Restricted | Open or reuse one `access_restore` card. A new card ends the run in `waiting`. |

**Approve** removes the restriction. **Deny** keeps it and allows a later request.
Either decision starts a [continuation](data_flow.md#waiting-on-a-person).

Removing the restriction directly also approves any pending card for it in the same transaction.

Both decisions and direct restoration require `approval:resolve`.
See [access routes](api_resources.md) and [`fleet_access_changed`](product_analytics.md).

### Wakes on

`trigger_add` saves a rule in `fleet.triggers`. [Schedules](data_flow.md#schedules) use separate timers.

| Kind | `source` | Fields | One per fleet | The turn it writes |
|---|---|---|---|---|
| `webhook` | The sender's lowercase name, never `approval` or `github` | `events`, `verifier_scheme`, `verifier_header`, `secret_name` | Per source | Actor `webhook:<source>`, from `POST /v1/webhooks/{fleet_id}/{source}` |
| `app_event` | `github` | `repositories`, `events` | One | Actor `github-app` ([GitHub App](apps.md#github-app-from-install-to-a-routed-event)) |
| `app_event` | `linear`, `jira` or `zoho` | Provider event names from [`envoy`](../../tests/fixtures/fleets/envoy.json) | Per source | Issue, comment or ticket event |
| `mention` | `slack` | `channel`, a Slack channel ID | One | Actor `slack:<team_id>:<user>` ([Slack mentions](slack_mentions.md)) |

A webhook row's signature follows one of the [signing recipes](apps.md#webhook-signing-recipes). The fleet page shows its URL to register with the sender.
The [`dispatcher` fixture](../../tests/fixtures/fleets/dispatcher.json) wakes on a schedule and a signed webhook.

The fleet uses `trigger_add`, `trigger_list` and `trigger_remove` at `/v1/runners/me/runs/{run_id}/triggers`.
The daemon checks that the runner still holds the assignment before it allows a change.

If `trigger_add` fails, read the reason it returns to the model. Check these four conditions.

- Has the account connected the provider for an `app_event` or `mention`?
- Does `secret_name` match a secret in the workspace vault?
- Does the webhook use the reserved source `approval` or `github`?
- Does this fleet already have a trigger with the same kind and source?

A person lists rows with `agentsfleet fleet triggers list` and removes one with `agentsfleet fleet triggers delete`.
Each add or remove writes the operator log `trigger_changed`.

The daemon [matches app events across the account](apps.md#github-app-from-install-to-a-routed-event) and skips fleets that restrict the provider.

### Talking to it

Use `agentsfleet fleet steer` or type in the chat. The response tells you when the fleet can read the message.

| Disposition | When |
|---|---|
| `folded` | The current run can read the message on its next model call. |
| `started` | The message starts a new run. |
| `queued` | The message must wait for earlier work. |

The dashboard names every send with an `operation_id`, so **Try again** never sends twice ([web app](web_app.md)).
When the CLI's live stream disconnects, it polls the saved turn to completion and reuses that response to show any saved task details.

A person reaches any fleet by name, written `@<NAME>`. The CLI and dashboard look the name up with `GET …/fleets?name=`, then send an ordinary message.

When a message is sent to another fleet, the dashboard keeps the current chat open and shows a receipt with **Open chat** for the recipient.
In Slack, the first word after the bot names the fleet ([Slack mentions](slack_mentions.md)).

[`dispatcher`](../../tests/fixtures/fleets/dispatcher.json) uses `fleet_activity` to find [`scout`](../../tests/fixtures/fleets/scout.json) in the same workspace.
Both are independent fleets. [Delegating to a subagent](thread_model.md#loopssubagent_roles-and-cross-turn-subagents) instead opens a child lane within one fleet.

```text
Person -> dispatcher   "Ask scout for today's word and tell me what she said."
dispatcher -> scout    fleet_steer sends the question and returns a receipt
scout -> dispatcher    fleet_steer sends the answer in a separate turn
dispatcher -> person   reports the word
```

The receiver sees `fleet:<fleet_id>` as the sender and uses its own permissions.
A receipt confirms delivery of the question. The answer can arrive later.

## Limits

- An unknown `@<NAME>` stops the send. The message never falls back to the open chat.
- Each fleet can have one trigger per kind and source. Connected services determine which sources it can use.
- Any fleet can message any active fleet in its workspace. There is no separate limit on the chain of messages. The shared balance limits spending.
- Treat forwarded text as outside input. The sender cannot lend the receiver its credentials.
- A GitHub trigger with no repository receives nothing. [Connecting Slack](slack_mentions.md) leaves the choice of fleet to you.

## Related pages

- [Data flow](data_flow.md): what each message, delivery and fire does inside the daemon.
- [Run flow](run_flow.md): the `envoy` fixture, from first message to a pull request's answer.
- [Apps](apps.md): how a workspace connects GitHub and Slack.
- [Capabilities](capabilities.md): what a run is told and what it holds.
- [Durable tasks](durable_tasks.md): work that continues across runs until it is done.
- [Web app](web_app.md): the fleet page, with its **Wakes on**, **Can access** and **Remembers** lists, and the chat.
