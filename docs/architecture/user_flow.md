---
type: explanation
audience: contributor
verified: 2026-12-20
executable: false
---

# User flow: what a fleet is and how it starts

You ask a fleet to watch a release. The next morning, it reports a failing check.

Which message started the work? Why could the fleet read the repository, and who could let it push a fix?

Follow the [example fleets](../../tests/fixtures/fleets/README.md) below or [trace one pull request](run_flow.md).
To try the product, start with [your first fleet](https://docs.agentsfleet.net/fleets/overview) or [install the command line](https://docs.agentsfleet.net/cli/install).

## What it is

A fleet is a long-lived AI agent in a workspace. A person starts it with one message, and it keeps working after the chat closes.

| Question | Answer |
|---|---|
| How does a fleet start? | A person's first message creates it, in the browser or with `agentsfleet fleet create` |
| What does it start with? | A name, a model, and a conversation. It starts without its own restrictions, repositories, triggers, or schedules. |
| How does it get access? | Every fleet automatically inherits its workspace's connected apps, host-bound secrets, and enabled MCP servers unless explicitly restricted per fleet. |
| What wakes it? | Messages, plus the triggers and schedules it adds when a person asks |
| Who can see it? | Every member of its workspace, from the moment it exists |
| What bounds its spending? | The payer's balance ([billing](billing.md)) |

### What a fleet is made of

| Part | Where it lives | Who sets it |
|---|---|---|
| Name | `fleet.fleets.name`, unique in the workspace | The create body, else `fleet-` and the last 12 hex digits of its ID; a person can rename it |
| Model | `fleet.fleets.tenant_model_id` | The create body, else the workspace's selected model; a person changes it ([models](models.md)) |
| Thread | `loops.threads`, whose ID is the fleet's | Written with the fleet; every message, delivery and schedule fire is a turn on it ([thread model](thread_model.md)) |
| Pinned memory | `memory.entries`, category `core` | The fleet, with `memory_store`, when a person asks, as for "Always link the evidence"; every later prompt carries it ([memory](memory.md)) |
| Access restrictions | `fleet.access_restrictions` | Empty by default; optional per-fleet opt-out of a workspace app, host-bound secret, or MCP server ([Access](#access)) |
| Repositories | `fleet.repositories` | Optional provider-agnostic checkout list (`github`, `gitlab`) and base branch ([Access](#access)) |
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

Every fleet inherits its workspace's connected apps, host-bound secrets, and enabled Model Context Protocol (MCP) servers on Turn 1.
There are zero approval cards and zero `request_access` hops.

When the workspace holds reachable sign-ins or MCP servers, the run lists them under `## Workspace apps` via `WorkspaceCapabilities`.
It prints `Signed in to: <host> (<name>), ...` plus enabled `mcp_servers`.
Secret values never appear in this list.

GitHub runs mint short-lived tokens at the installation's authorized scope, narrowed internally to `read` for read-only subagents and read-only durable tasks.
Optional checkout repositories live in `fleet.repositories` as plain configuration (`github` and `gitlab`) with no approval cards.

In **New fleet** and **Summary → Sources**, **Connect a repository provider →** opens **Apps & tools** in the current workspace.
If a provider is connected but exposes no repositories, **Manage repository access →** opens the same page.

When repositories are available, the picker lets you choose them. Saved selections stay editable if a provider disconnects.
A failed directory request offers **Try again**.

A person can opt one fleet out of any workspace app, host-bound secret, or MCP server under **Can access**.
Use **Restrict**, `POST F/access-restrictions`, or `agentsfleet fleet access restrict`.

Restricting one fleet leaves other fleets unchanged.
A live run keeps credentials it already received, and the restriction takes effect on the next mint and run.

Only if a fleet needs a resource that was explicitly restricted on it does the fleet call `request_access({name})`:

```text
Run                     agentsfleetd                         Person
 |-- request_access ------>|                                    |
 |   {name}                | is it restricted on this fleet?    |
 |<-- [kind] sentence -----| refused (not connected / unknown)  |
 |<-- covered -------------| not restricted: already available  |
 |                         | restricted: one access_restore     |
 |                         | card raised ---------------------->|
 |   run ends waiting      |<------------- Approve or Deny -----|
 |                         | Approve deletes restriction &      |
 |                         | resumes; Deny keeps restriction    |
 |<== new run resumes, holding the resource or knowing no ======|
```

**Who decides.** Deciding through `POST …/approvals/{id}/approve|deny` or lifting a restriction (`DELETE F/access-restrictions/{id}`) requires `approval:resolve`.
Lifting a restriction directly atomically approves any open `access_restore` card and resumes the waiting turn.

- **Approve** deletes the `fleet.access_restrictions` row so future runs inherit the resource again.
- **Deny** leaves the restriction in place; a later `request_access` raises a fresh card.

Either answer starts a [new turn](data_flow.md#waiting-on-a-person) to continue the work.

The daemon records `fleet_access_changed` for each request, approval, denial, restriction, and restoration. See [product analytics](product_analytics.md).

The [policy for each run](capabilities.md#the-runs-policy) combines workspace connections, host-bound secrets, and enabled MCP servers minus `fleet.access_restrictions`, plus configured checkout repositories from `fleet.repositories`.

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

- Has the workspace connected the provider for an `app_event` or `mention`?
- Does `secret_name` match a secret in the workspace vault?
- Does the webhook use the reserved source `approval` or `github`?
- Does this fleet already have a trigger with the same kind and source?

A person lists rows with `agentsfleet fleet triggers list` and removes one with `agentsfleet fleet triggers delete`.
Each add or remove writes the operator log `trigger_changed`.

The daemon matches `fleet.triggers` within the destination `workspace_id`.
A trigger stops delivering events while that service is restricted on the fleet.

### Talking to it

Use `agentsfleet fleet steer` or type in the chat. The response tells you when the fleet can read the message.

| Disposition | When |
|---|---|
| `folded` | The current run can read the message on its next model call. |
| `started` | The message starts a new run. |
| `queued` | The message must wait for earlier work. |

The dashboard names every send with an `operation_id`, so **Try again** never sends twice ([web app](web_app.md)).
When the CLI's live stream disconnects, it polls the saved turn to completion and reuses that response to show any saved task details.

A person reaches any fleet by name, written `@<NAME>`. The CLI and dashboard resolve the name with `GET …/fleets?name=`.

When you address another fleet from a dashboard chat, the receipt offers **Open chat** for the recipient.
The recipient runs the request separately, including any attached files. Its first successful answer appears in both chats and wakes the source fleet, even if you close the dashboard.

Either fleet can continue the exchange with `fleet_steer` while work remains. Only the original address returns an answer automatically.
Each new turn can use tokens.

Direct messages and self-addresses stay in their own chat.
In Slack, the first word after the bot names the fleet ([Slack mentions](slack_mentions.md)).

A fleet can ask another fleet in the same workspace for help with `fleet_steer`.
The sender gets a receipt immediately. The other fleet can send an answer back later.

Use `request` for work, `question` for information, `result` for findings or `blocker` when another fleet needs to act.

A receipt needs no reply. If a fleet calls the tool with `acknowledgment`, only the sender sees the receipt. The recipient gets no message, turn or model call.

The daemon compares the last pair of messages with the next pair between the same two fleets. If both sides repeat their exact masked words, it returns `unchanged` to the sender and skips the fourth turn. Changing only the intent label cannot restart that exchange.

Include the changed step or result when repeating work, such as “Shard 4 passed.” A new message, another peer or a fresh conversation proceeds without a hop limit. The check cannot recognize every paraphrase of a courtesy reply.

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
- You can create a fleet before connecting workspace apps. Once connected, existing fleets inherit access automatically.
- Each fleet can have one trigger per kind and source. Connected services determine which sources it can use.
- Any fleet can message any active fleet in its workspace. There is no separate limit on the chain of messages. The shared balance limits spending.
- A message carries text. The receiving fleet uses its own permissions, so treat instructions forwarded from outside sources with care.
- A GitHub trigger with no repository receives nothing. [Connecting Slack](slack_mentions.md) leaves the choice of fleet to you.

## Related pages

- [Data flow](data_flow.md): what each message, delivery and fire does inside the daemon.
- [Run flow](run_flow.md): the `envoy` fixture, from first message to a pull request's answer.
- [Apps](apps.md): how a workspace connects GitHub and Slack.
- [Capabilities](capabilities.md): what a run is told and what it holds.
- [Durable tasks](durable_tasks.md): work that continues across runs until it is done.
- [Web app](web_app.md): the fleet page, with its **Wakes on**, **Can access** and **Remembers** lists, and the chat.
