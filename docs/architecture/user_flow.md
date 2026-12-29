---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# How a fleet starts and who can use it

Your first message creates a fleet. Its access settings determine which resources it can use.
A trigger or schedule can start another run after you close the chat.

[Create your first fleet](https://docs.agentsfleet.net/quickstart) or [trace a pull request review](run_flow.md).

## What it is

A fleet is an agent in one workspace. It keeps its conversation, model selection and memory between runs.
People with access to the workspace can read the conversation with `fleet:read` and send messages with `fleet:write`.

The account pays for runtime. [Who pays for model calls](billing.md) depends on whose key the fleet uses.

### What a fleet is made of

| Part | Where it lives | Who sets it |
|---|---|---|
| Name | `fleet.fleets.name`, unique in the workspace | The create body, else `fleet-` and the last 12 hex digits of its ID; a person can rename it |
| Model | `fleet.fleets.tenant_model_id` | The caller selects a model or accepts the account default. See [models and keys](models.md). |
| Thread | `loops.threads`, whose ID is the fleet's | Written with the fleet; every message, delivery and schedule fire is a turn on it ([thread model](thread_model.md)) |
| Pinned memory | `memory.entries`, category `core` | The fleet, with `memory_store`, when a person asks, as for "Always link the evidence"; every later prompt carries it ([memory](memory.md)) |
| Access restrictions | `fleet.access_restrictions` | An account member can [restrict a resource for one fleet](#access). New fleets have no restrictions. |
| Repositories | `fleet.repositories` | The caller can choose repositories and base branches at creation or [edit them later](#access). |
| Triggers | `fleet.triggers` | The fleet, with `trigger_add`; a person can remove them (see [Wakes on](#wakes-on)) |
| Schedules | `fleet.schedules` and `loops.timers` | A person can create a schedule. The fleet can set its own timer with `schedule` ([schedules](data_flow.md#schedules)) |
| Network | `fleet.fleets.http_egress` and `package_domains` | New fleets start with **Public internet** on (`public`). A person or an API key with `fleet:write` can turn it off, or allow only **Packages**. See [network access](runner_execution.md#network-egress). |

## Why it exists

You can start a fleet with a message, then give it more work as you learn what it needs.
A saved instruction like “watch this repository” can guide the next run. The runner still checks [permissions](capabilities.md) before it lets a tool act.

## How it behaves

### Starting a fleet

Choose [**New fleet**](web_app.md#new-fleet) or run `agentsfleet fleet create`. Both send `POST /v1/workspaces/{workspace_id}/fleets`.

If the connection drops, see [how to retry without creating two fleets](data_flow.md#create-and-recovery).
The [command-line guide](https://docs.agentsfleet.net/cli/flags) lists the flags.

### Access

A fleet inherits the account’s connected apps and enabled Model Context Protocol (MCP) servers.
It can also use secrets bound to hosts in its own workspace.
The fleet needs no approval to use a resource it already has.

`WorkspaceCapabilities` lists available hosts, secret names and servers in the prompt. It omits secret values.

For GitHub, the runner uses a short-lived installation token. Read-only subagents and read-only durable tasks get read access.

A checkout in `fleet.repositories` selects a repository and base branch. Adding one does not grant access to the provider.

In **New fleet** and **Summary → Sources**, **Connect a repository provider →** opens **Apps & tools** in the current workspace.
If a provider is connected but exposes no repositories, **Manage repository access →** opens the same page.

When repositories are available, the picker lets you choose them. Saved selections stay editable if a provider disconnects.
A failed directory request offers **Try again**.

To block a resource for one fleet, open **Summary → Environment → Can access**.
Choose **Restrict** or use `agentsfleet fleet access restrict`. Both send `POST F/access-restrictions`, where `F` is the [fleet path](api_resources.md#what-it-is).

Restricting one fleet leaves other fleets unchanged.
A live run keeps credentials it already received, and the restriction takes effect on the next mint and run.

The [`smith` fixture](../../tests/fixtures/fleets/smith.json) exercises both inherited and restricted access to `sandbox-secret`.
When a fleet calls `request_access({name})`, the daemon checks the named resource.

| Resource | Result |
|---|---|
| Missing or disconnected | The tool explains why the fleet cannot use the resource. |
| Already available | The tool confirms access. The run continues. |
| Restricted on this fleet | The daemon opens an `access_restore` card and the run waits for a decision. |

To approve or deny the request, you need `approval:resolve`.
The dashboard sends `POST …/approvals/{id}/approve` or `POST …/approvals/{id}/deny`.

- **Approve** removes the restriction. Future runs inherit the resource again.
- **Deny** keeps the restriction. A later request opens a new card.

Removing the restriction directly with `DELETE F/access-restrictions/{id}` also requires `approval:resolve`.
The daemon approves any open request for that resource and resumes the waiting turn in the same transaction.

Either answer starts a [new turn](data_flow.md#waiting-on-a-person) to continue the work.

The daemon records `fleet_access_changed` for each request, approval, denial, restriction, and restoration. See [product analytics](product_analytics.md).

See [how the daemon builds the policy for a run](capabilities.md#the-runs-policy).

### Wakes on

A new message can wake a fleet. A trigger tells it which outside events to watch.
A schedule can start work even if nobody sends a message and no event arrives.

The fleet uses `trigger_add` to save a rule in `fleet.triggers`. Here are three examples.

| Kind | `source` | Fields | One per fleet | The turn it writes |
|---|---|---|---|---|
| `webhook` | The sender's lowercase name, never `approval` or `github` | `events`, `verifier_scheme`, `verifier_header`, `secret_name` | Per source | Actor `webhook:<source>`, from `POST /v1/webhooks/{fleet_id}/{source}` |
| `app_event` | `github` | `repositories`, `events` | One | Actor `github-app` ([GitHub App](apps.md#github-app-from-install-to-a-routed-event)) |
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

For GitHub and Slack, the daemon looks for eligible fleets across the connected account’s workspaces.
A trigger stops delivering events while that service is restricted on the fleet.

### Talking to it

Use `agentsfleet fleet steer` or type in the chat. The response tells you when the fleet can read the message.

| Disposition | When |
|---|---|
| `folded` | The current run can read the message on its next model call. |
| `started` | The message starts a new run. |
| `queued` | The message must wait for earlier work. |

The dashboard includes an `operation_id` so the daemon can recognize a [retry of the same request](web_app.md#sending-and-reconnecting).
If the command-line client loses the stream, it reads the saved turn.

#### Fleet-to-fleet messages

In the dashboard, type `@scout` in the `dispatcher` chat and send a question.
The dashboard resolves the name in the workspace and sends the message to `scout`.
The receipt links to the recipient with **Open chat**.

```text
You in dispatcher  ── @scout Which check failed? ──► scout
dispatcher         ◄── The export test failed. ───── scout
```

The recipient handles the request and any attachments in a separate run.
If `dispatcher` is still active, the first successful answer appears in both chats and wakes `dispatcher` even after you close the dashboard.
That return message has no return address, so the next answer stays in `dispatcher`.

A direct message, including `agentsfleet fleet steer @scout`, goes to the recipient’s chat.
Addressing the current fleet also keeps the reply in that chat.
[Slack mentions](slack_mentions.md) follow Slack’s routing rules.

Either fleet can call `fleet_steer` to continue the work. The sender gets a receipt straight away.
Each new turn can use tokens.

| Intent | When to use it |
|---|---|
| `request` | Ask the other fleet to do work. |
| `question` | Ask for information. |
| `result` | Report a finding. |
| `blocker` | Explain what another fleet must do before work can continue. |
| `acknowledgment` | Record receipt locally. The other fleet gets no message, turn or model call. |

If both fleets repeat the same exchange, the daemon returns `unchanged` on the fourth message and skips that turn.
It compares each sender’s text after masking. Changing only the intent makes no difference.

The check cannot recognize every paraphrase. Skip courtesy replies and send new information such as “Shard 4 passed.”

The [`dispatcher` and `scout` test fleets](../../tests/fixtures/fleets/README.md) demonstrate the two messages with a simple question.

```text
person in the dispatcher chat: "Ask scout for today's word and tell me what it said."

dispatcher      fleet_activity()                              finds scout's ID
                fleet_steer(fleet_id=<SCOUT_ID>, intent="question", text="what is today's word?")
                answers at once: "asked scout"                it does not wait
scout           runs under its own restrictions; its message begins
                [from fleet dispatcher, fleet_id <ID>; ...]
                fleet_steer(fleet_id=<DISPATCHER_ID>, intent="result", text="today's word is ...")
dispatcher      wakes for a second run: "scout said ..."
```

For admitted work, the daemon records `fleet:<fleet_id>` as the sender and starts a separate turn.
To check another fleet’s status without sending a message, call `fleet_activity()`.

## Limits

- An unknown `@<NAME>` stops the send. The message never falls back to the open chat.
- When the account connects an app, existing fleets inherit it unless a restriction blocks access.
- Each fleet can have one trigger per kind and source. Connected services determine which sources it can use.
- Any fleet can message any active fleet in its workspace. There is no hop limit. Each run follows the same [billing rules](billing.md) as other work.
- A message carries text. The receiving fleet uses its own permissions, so treat instructions forwarded from outside sources with care.
- A GitHub trigger with no repository receives nothing. [Connecting Slack](slack_mentions.md) leaves the choice of fleet to you.

## Related pages

- [Data flow](data_flow.md): what each message, delivery and fire does inside the daemon.
- [Run flow](run_flow.md): the `envoy` fixture, from first message to a pull request's answer.
- [Apps](apps.md): how a workspace connects GitHub and Slack.
- [Capabilities](capabilities.md): what a run is told and what it holds.
- [Durable tasks](durable_tasks.md): work that continues across runs until it is done.
- [Web app](web_app.md): the fleet page, with its **Wakes on**, **Can access** and **Remembers** lists, and the chat.
