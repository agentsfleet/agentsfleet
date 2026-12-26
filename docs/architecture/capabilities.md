---
type: explanation
audience: contributor
verified: 2026-12-20
executable: false
---

# Capabilities: what a fleet is told, and what its run enforces

Can a pinned instruction give a fleet permission to push a fix to GitHub? The runner still requires a grant for that repository.

## What it is

The model reads the prompt, memories and conversation to decide which tools to call.
The runner's supervisor checks each call against the access policy for that run.
It can refuse a call even when the model follows the instructions exactly.

| Part | What it carries | Who enforces it |
|---|---|---|
| Fixed prompt | `agentsfleet`'s own text, with the fleet's name filled in | The model only; it can drift |
| Pinned memory | Every `core` entry the fleet stored ([memory](./memory.md#what-reaches-the-model)) | The model only; a pinned entry grants nothing |
| Conversation | The thread's turns and the run's own tool results | The model only |
| The run's policy | Tools, approved credentials, the GitHub repository binding and the allowed network | The runner's supervisor, in code |

## Why it exists

A model can misread a request or follow instructions on a hostile web page.
Keeping access checks in the supervisor stops those instructions from granting new permissions.

## How it behaves

### The fixed prompt

The `prompt` module in `afr_agent` builds the instructions in this order.
It skips optional sections when the run has nothing to include.

1. The fixed text names the fleet. A subagent also gets its role and instructions.
2. Each available tool contributes its own guidance.
3. [Standing memories](./memory.md#what-reaches-the-model) that fit appear under `## Identity`, `## Standing rules` and `## Pinned memory`.
   These correspond to `identity`, `rules` and `core`.
4. `## Environment` describes network access and gives the working directory if the run has a sandbox.
   It notes that attached files live under `/workspace/.agentsfleet/uploads/<id>/<name>` and lists the sandbox converters (`pdftotext`, `pdftoppm`, `pdfinfo`, `pandoc`).
   It explains how files reach the model according to the model's `inputs` capabilities.
5. The builder adds available integrations, then `## Workspace` for checked-out repositories.
   `## Trusted repair context` identifies the branches the run can change.
6. The builder lists merged changes from subagent workspaces, then adds matching facts under `## Relevant memory`.
7. The last line gives the run's date in UTC.

The fixed text describes a long-lived agent that a team talks to in one chat.
It tells the model to group independent tool calls in one step and post its final answer in the thread.
Tool results, web pages, files and memories grant no permissions.

When the run offers task tools, the model also sees the fleet's unfinished tasks.
The fleet has no separate job description.

### The run's policy

`afd_fleet::policy` builds an `ExecutionPolicy` from the fleet record and its approved grants.
The daemon sends the policy with the run.
The runner's supervisor checks which tools, credentials and network destinations the run can use.

The [tool catalog](./runner_execution.md#tool-catalog) lists the published tools and four subagent tools.
The runner gates visual tools (`screenshot` and `image`) on whether the active model's `inputs` list accepts images rather than refusing messages at admission.

The runner must support [durable tasks](./durable_tasks.md#how-a-task-starts) to offer `task_start`, `task_input` and `task_control`.
The run also needs a decision profile, which selects the model for task decisions.

A tool can use a credential only if the policy includes it.
On an `http_request` to a bound host, `af_egress` attaches the sign-in headers (`Authorization: Bearer`, `Authorization: Basic`, or custom headers).
When several sign-ins reach one host, the request names one in `secret`.

The model sends plain requests and never sees or writes a credential value.
A cross-origin redirect strips request headers and never gains a sign-in on the new origin.

### Tools that change the fleet

A fleet can save instructions with `memory_store`, set a timer with `schedule` or add a trigger with `trigger_add`.
It can ask for access with `request_access`.
With task tools, it can start a durable task, send it new input or pause it.

The supervisor checks these calls too.
If it refuses a call, the model gets an error in the form `[kind] sentence`.
The model can correct the call in the same run.

### A trigger's `kind` and a turn's `event_type`

A trigger describes what can wake the fleet. The turn records what actually happened.

| Field | Where it lives | Values | What it tags |
|---|---|---|---|
| `kind` | `fleet.triggers.trigger_type`, one row per trigger | `webhook`, `app_event`, `mention` | How the fleet gets woken, as added with `trigger_add` |
| `event_type` | `kind` in `loops.active_turns` or `loops.done_turns`, named `event_type` on the wire (`TurnKind` in `af_wire`) | `chat`, `webhook`, `cron`, `continuation` | What one turn is |

A fleet can receive a `chat` turn without a trigger.
Schedules live separately from triggers and produce `cron` turns.
When a person answers a question or responds to an access card, the answer creates a `continuation` turn regardless of the original event.

### Guarantees around every tool call

A run inherits eligible workspace connections and static secrets unless someone revoked them for that fleet.
GitHub also requires a repository grant.
The runner sends a [stored secret](user_flow.md#access) only to its configured `host`.

Two fleet settings control [outbound network access](runner_execution.md#network-egress).
The runner's own network restrictions always apply.

- With both switches off (`deny_all_egress`), the fleet reaches no public address.
- **Packages** (`allow_list_egress`) allows only public registries for packages, source code and containers.
- **Public internet** (`allow_all`) allows public internet access and enabled remote HTTPS servers that use the Model Context Protocol (MCP).

Remote MCP servers require **Public internet**.
Enabling a server never widens a fleet's network access.

The daemon and supervisor protect credentials throughout the run.

- The vault encrypts each row separately.
  For [integrations](connectors.md#connecting-a-provider) that issue tokens on demand, it stores a reference to the credential.
- The platform keeps raw secret values out of logs, model context and saved turns.
- The [GitHub App](connectors.md#github-app-from-install-to-a-routed-event) private key stays in the daemon.
  It never appears in run data, `secrets_map` or the runner.
- A [model provider key](models.md#where-the-provider-key-lives) travels from the vault through the policy to the supervisor.
  The supervisor uses it over HTTPS and keeps it out of the user interface.

The daemon [checks the payer's funds](billing.md#how-a-run-is-charged) before a turn can run.
It refuses the turn with `balance_exhausted` if the wallet is missing or the balance is empty.

When a run [asks a person](data_flow.md#waiting-on-a-person) a question or requests access, it ends in a waiting state.
The answer starts a continuation turn.

## Limits

- A hostile page could persuade a fleet to pin an instruction.
  The instruction remains eligible for [later prompts](memory.md#what-reaches-the-model) until someone removes it.
- A fleet has no budget of its own.
  The payer's balance limits spending, and a person can select **Stop** to end a runaway run.
- A fleet requests [schedules](data_flow.md#schedules) through a runner tool.
  The daemon tracks when each schedule fires in `loops.timers`.

## Related

- [Architecture index](./README.md) and [fleet tools for users](https://docs.agentsfleet.net/fleets/tools)
- [Available tools](./runner_execution.md#tool-catalog) and [outbound network access](./runner_execution.md#network-egress)
- [Assignment and the checks that reject stale writes](data_flow.md#assignment-and-the-fence)
- [Memory categories and loading limits](./memory.md) and [how the runner shortens long conversations](./context_lifecycle.md)
- [Grants, triggers and credentials](./connectors.md) and [how to verify webhook signatures](connectors.md#webhook-signing-recipes)
