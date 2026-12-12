---
type: explanation
audience: contributor
verified: 2026-12-11
product_version: 0.110.0
executable: false
---

# Capabilities: what a fleet is told, and what its run enforces

> Read this when you need to know what stops a fleet, as opposed to what its model was asked to do. Parent: [`README.md`](./README.md) · User-facing: [docs.agentsfleet.net/fleets/tools](https://docs.agentsfleet.net/fleets/tools).

## What it is

A fleet's capabilities sit in two layers.
The soft layer is what the language model reads: the fixed prompt, its pinned memory and the conversation.
The hard layer is the run's policy, which the runner's supervisor enforces outside the model's reach.

| Part | What it carries | Who enforces it |
|---|---|---|
| Fixed prompt | `agentsfleet`'s own text, with the fleet's name filled in | The model only; it can drift |
| Pinned memory | Every `core` entry the fleet stored ([memory](./memory.md#what-reaches-the-model)) | The model only; a pinned entry grants nothing |
| Conversation | The thread's turns and the run's own tool results | The model only |
| The run's policy | Tools, approved credentials, the GitHub repository binding and the allowed network | The runner's supervisor, in code |

## Why it exists

A model can misread its prompt, or a hostile web page can talk it into something.
The soft layer is where a fleet learns what to do.
The runner enforces the fleet's access policy. Instructions in a prompt cannot grant access.

## How it behaves

### The fixed prompt

The prompt builder (`afr_agent`'s `prompt` module) joins these blocks, in this order:

1. The fixed text, with the fleet's name filled in.
2. `## Environment`: the network policy, the working directory when a sandbox exists, and a note when the model cannot read images.
3. `## Trusted repair context` on a write-bound run, and `## Workspace` when the run has checkouts.
4. `## Pinned memory` when the fleet has `core` entries ([memory](./memory.md#what-reaches-the-model)).
5. The run's date in UTC.

The fixed text calls the fleet a long-lived agent a team talks to in one chat, and says its final answer appears in the thread.
It tells the model to group independent tool calls in one step.
Tool outputs, web pages, files and memories are data, and they grant no permission.

Guidance for a tool travels with that tool, so a run offered fewer tools reads less.
A run offered the task tools also gets its fleet's unfinished tasks.
A fleet has no written job description beyond this text and its conversation.

### The run's policy

`afd_fleet::policy` builds each run's `ExecutionPolicy` from the fleet row and its approved grants.
It travels in the run payload, and the runner's supervisor refuses any tool call outside it.
The fleet's two network toggles set its policy inside the runner's posture: `allow_all`, `deny_all_egress` or `allow_list_egress`.

A fleet gets the published tools and four subagent tools ([tool catalog](./runner_execution.md#tool-catalog)).
A tool that needs a credential can use it only when the run's policy includes it.
`task_start`, `task_input` and `task_control` appear only when the runner is task-capable and the run carries a decision profile ([durable tasks](./durable_tasks.md#how-a-task-starts)).

Placeholders such as `${secrets.NAME.host}` resolve at send time in `af_egress`.
They resolve in two places only: the `Authorization` header's value and the URL's whole host.

### Tools that change the fleet

A fleet can save instructions with `memory_store`, set a timer with `schedule`, add a trigger with `trigger_add` or ask for access with `request_access`.
It can also start a durable task, send it new input or pause it. These actions still depend on the run's policy.
A refused call returns to the model as `[kind] sentence`, and the model may correct it in the same run.

### A trigger's `kind` and a turn's `event_type`

A trigger describes what can wake the fleet. The turn records what actually happened.

| Field | Where it lives | Values | What it tags |
|---|---|---|---|
| `kind` | `fleet.triggers.trigger_type`, one row per trigger | `webhook`, `app_event`, `mention` | How the fleet gets woken, as added with `trigger_add` |
| `event_type` | `kind` in `exec.inbox` or `exec.messages`, named `event_type` on the wire (`TurnKind` in `af_wire`) | `chat`, `webhook`, `cron`, `continuation` | What one turn is |

A fleet needs no trigger to receive a `chat` turn, and no trigger row holds a schedule; a schedule's fire arrives as `cron`.
A person's answer to a question or an access card writes a `continuation` turn, whatever woke the original one.

### Guarantees around every tool call

The daemon and the runner's supervisor enforce these outside the model:

- A run inherits eligible workspace connections and static secrets unless revoked for that fleet. GitHub needs a repository grant. A stored secret goes only to its own `host` ([access](user_flow.md#access)).
- Network egress uses a strict 3-posture firewall: **Restrict** (no public internet), **Packages** (public package/source/container registries only), or **Allow all** (public internet + enabled remote HTTPS MCP servers). Remote MCP endpoints require **Allow all** and never auto-widen a restricted fleet. No fleet's network exceeds the runner's assigned posture ([network egress](runner_execution.md#network-egress)).
- Vault rows are encrypted per row, and a mintable integration stores a handle, never a token ([connectors](connectors.md#connecting-a-provider)).
- The platform never logs raw secret bytes, echoes a secret into the fleet's context or saves one in a turn.
- The GitHub App private key never leaves the daemon; the run envelope, the `secrets_map` and the runner never carry it ([GitHub App](connectors.md#github-app-from-install-to-a-routed-event)).
- A provider key goes from the vault to the policy to the supervisor to HTTPS, never to a user-facing surface ([models](models.md#where-the-provider-key-lives)).
- A turn is refused `balance_exhausted` when the payer's balance is empty or no wallet row exists ([the funds check](billing.md#credit-tranches-per-attempt-holds-and-fail-closed-authorization)).
- A question or an access request ends the run waiting, and the answer writes a continuation turn ([waiting on a person](data_flow.md#waiting-on-a-person)).

The fence and the queue are in [data flow](data_flow.md#assignment-and-the-fence), signed ingress in [connectors](connectors.md#webhook-signing-recipes) and compaction in [context lifecycle](context_lifecycle.md).

## Limits

The soft layer has its own limits:

- A pinned entry stays in every later prompt until a person removes it, including one a hostile page talked the fleet into ([memory](memory.md#what-reaches-the-model)).
- No fleet has a budget of its own; the payer's balance and a person's Stop bound a runaway run.
- A fleet's schedules go through a runner verb; the daemon and its hosted scheduler keep the clock ([schedules](data_flow.md#schedules)).

## Related

- [`runner_execution.md`](./runner_execution.md#tool-catalog): the tool catalog.
- [`memory.md`](./memory.md): categories, pinning and the load window.
- [`context_lifecycle.md`](./context_lifecycle.md): compaction near the model's window.
- [`connectors.md`](./connectors.md): grants, triggers and the credential broker.
- [`runner_execution.md`](./runner_execution.md#network-egress): the egress model.
