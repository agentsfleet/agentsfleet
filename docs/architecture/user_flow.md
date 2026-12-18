---
type: explanation
audience: contributor
verified: 2026-12-11
executable: false
---

# User flow: what a fleet is and how it starts

You ask a fleet to watch a release. The next morning, it reports a failing check.

Which message started the work? Why could the fleet read the repository, and who could let it push a fix?

Follow the [example fleets](../../tests/fixtures/fleets/README.md) below or [trace one pull request](run_flow.md).
To try the product, start with [your first fleet](https://docs.agentsfleet.net/fleets) or [install the command line](https://docs.agentsfleet.net/cli/install).

## What it is

A fleet is a long-lived AI agent in a workspace. A person starts it with one message, and it keeps working after the chat closes.

| Question | Answer |
|---|---|
| How does a fleet start? | A person's first message creates it, in the browser or with `agentsfleet fleet create` |
| What does it start with? | A name, a model and a conversation. It starts without its own grants, triggers or schedules. |
| How does it get access? | The run inherits eligible workspace connections and static secrets. GitHub also needs a repository grant. |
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
| Grants | `connector.integration_grants` | Auto-approved on first request for connected workspace integrations and stored secrets; explicit per-fleet revoke requires human re-approval ([Access](#access)) |
| Triggers | `fleet.triggers` | The fleet, with `trigger_add`; a person can remove them (see [Wakes on](#wakes-on)) |
| Schedules | `fleet.schedules` and `loops.timers` | A person can create a schedule. The fleet can set its own timer with `schedule` ([schedules](data_flow.md#schedules)) |
| Network | `fleet.fleets.http_egress` and `package_domains` | New fleets start on **Allow all** (`public`). Only a signed-in person can switch to **Restrict** or **Packages**. See [network access](runner_execution.md#network-egress). |

## Why it exists

You can start a fleet with a message, then give it more work as you learn what it needs.
A saved instruction like “watch this repository” can guide the next run. The runner still checks [permissions](capabilities.md) before it lets a tool act.

## How it behaves

### Starting a fleet

Choose [**New fleet**](web_app.md#new-fleet) or run `agentsfleet fleet create`. Both send `POST /v1/workspaces/{workspace_id}/fleets`.

If the connection drops, see [how to retry without creating two fleets](data_flow.md#create-and-recovery).
The [command-line guide](https://docs.agentsfleet.net/cli) lists the flags.

### Access

Each run inherits the workspace's connected services and static secrets unless someone revoked access for that fleet. GitHub is the exception. Its grant must name the repositories and the access level.

When the workspace has reachable sign-ins or MCP servers, the run lists them under `## Workspace integrations` via `WorkspaceCapabilities` (`sign_ins` as `Signed in to: <host> (<name>), ...`, and `mcp_servers`). Secret values never appear in this list.

A question or a pending access request can pause the run. Revoking access on one fleet leaves the others unchanged.

For a repository, the fleet calls `request_access` with `name` and `scope`.
For a website, it asks for a hostname with `host`. It can also ask to restore access that someone revoked.

```text
Run                     agentsfleetd                         Person
 |-- request_access ------>|                                    |
 |   {name, scope?}        | is it a vault secret, host or      |
 |                         | connected provider?                |
 |<-- [kind] sentence -----| refused: no row, no card           |
 |<-- covered -------------| already covered: no card           |
 |<-- approved ------------| connected integration or stored    |
 |   run ends waiting      | secret (not revoked, not fleet):   |
 |                         | connection resolves card & resumes |
 |                         | else (revoked/fleet-origin):       |
 |                         | grant pending + one card --------->|
 |   run ends waiting      |<------------- Approve or Deny -----|
 |                         | grant approved or revoked,         |
 |                         | answer turn written                |
 |<== new run resumes, holding the credential or knowing no ====|
```

**What the daemon checks.** The request names either a credential or a web host.

- A credential must match a workspace secret or a connected provider. A secret can go only to its approved host.
- For `github`, specify the repositories and read or write access. You can pin a base branch with `base` or set `bases` per repository.
- For web access, supply the hostname and matching evidence. Leave out the scheme and path.

If the daemon refuses the request, the tool receives a reason in the form `[kind] sentence`.
The run continues. The daemon creates no card, and a repeat request for a pending grant creates no duplicate.

**Who approves.** A workspace connection can cover a stored secret or a connected service.
That approval applies when no fleet started the turn and no person revoked the grant.

A wider GitHub grant keeps existing write access and pinned branches when it adds repositories.
If a fleet started the turn or someone revoked access, the daemon sets the grant to `pending`.
A person sees one card in **Summary** with the new scope in `requested_scope`.

The card stays usable during a refresh. The turn enters `waiting`, so later messages can still run.

Only a signed-in person can decide through the API. An API key receives HTTP 403.
For Slack callbacks, the daemon verifies the signature.

- **Approve** copies `requested_scope` into `scope`.
- **Deny** marks the grant `revoked`. Another request will need a person’s decision.

Either answer starts a [new turn](data_flow.md#waiting-on-a-person) to continue the work.

**What changes after a revocation.** Use `agentsfleet fleet grants revoke` or choose **Remove** under **Can access**.
Revocation takes effect from the fleet's next run; a live run keeps credentials it already received, while the next token mint request and the next run use the updated grant.

The daemon records `fleet_access_changed` for each request, approval, denial and revocation. See [product analytics](product_analytics.md).

The [policy for each run](capabilities.md#the-runs-policy) combines workspace access with the fleet’s grants.
GitHub grants identify repositories. The runner gets secret names and the hosts allowed to receive each secret.

### Wakes on

A new message can wake a fleet. A trigger tells it which outside events to watch.
A schedule can start work even if nobody sends a message and no event arrives.

The fleet uses `trigger_add` to save a rule in `fleet.triggers`. Here are three examples.

| Kind | `source` | Fields | One per fleet | The turn it writes |
|---|---|---|---|---|
| `webhook` | The sender's lowercase name, never `approval` or `github` | `events`, `verifier_scheme`, `verifier_header`, `secret_name` | Per source | Actor `webhook:<source>`, from `POST /v1/webhooks/{fleet_id}/{source}` |
| `app_event` | `github` | `repositories`, `events` | One | Actor `github-app` ([GitHub App](connectors.md#github-app-from-install-to-a-routed-event)) |
| `mention` | `slack` | `channel`, a Slack channel ID | One | Actor `slack:<team_id>:<user>` ([Slack mentions](slack_mentions.md)) |

A webhook row's signature follows one of the [signing recipes](connectors.md#webhook-signing-recipes). The fleet page shows its URL to register with the sender.
The [`release-scout` fixture](../../tests/fixtures/fleets/release-scout.json) wakes on a schedule and a signed webhook.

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
A trigger can deliver an event without a grant. The fleet still needs permission to call the service.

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
In Slack, the first word after the bot names the fleet ([Slack mentions](slack_mentions.md)).

A fleet can ask another fleet in the same workspace for help with `fleet_steer`.
The sender gets a receipt immediately. The other fleet can send an answer back later.

The [`release-scout` and `research-chat` test fleets](../../tests/fixtures/fleets/README.md) demonstrate the two messages with a simple question.

```text
person in the release-scout chat: "Ask research-chat for today's word and tell me what it said."

release-scout   fleet_activity()                              finds research-chat's ID
                fleet_steer(<research-chat ID>, "what is today's word?")
                answers at once: "asked research-chat"        it does not wait
research-chat   runs under its own grants; its message begins
                [from fleet release-scout, fleet_id <ID>; ...]
                fleet_steer(<release-scout ID>, "today's word is ...")
release-scout   wakes for a second run: "research-chat said ..."
```

The daemon records `fleet:<fleet_id>` as the sender. The message starts a separate turn.
To check another fleet’s status without sending a message, call `fleet_activity()`.

## Limits

- An unknown `@<NAME>` stops the send. The message never falls back to the open chat.
- You can create a fleet before you grant access. The fleet can ask for the credentials later.
- Each fleet can have one trigger per kind and source. Connected services determine which sources it can use.
- Any fleet can message any active fleet in its workspace. There is no separate limit on the chain of messages. The shared balance limits spending.
- A message carries text. The receiving fleet uses its own permissions, so treat instructions forwarded from outside sources with care.
- A GitHub trigger with no repository receives nothing. [Connecting Slack](slack_mentions.md) leaves the choice of fleet to you.

## Related pages

- [Data flow](data_flow.md): what each message, delivery and fire does inside the daemon.
- [Run flow](run_flow.md): the `live-connectors` fixture, from first message to a pull request's answer.
- [Connectors](connectors.md): how a workspace connects GitHub and Slack.
- [Capabilities](capabilities.md): what a run is told and what it holds.
- [Durable tasks](durable_tasks.md): work that continues across runs until it is done.
- [Web app](web_app.md): the fleet page, with its **Wakes on**, **Can access** and **Remembers** lists, and the chat.
