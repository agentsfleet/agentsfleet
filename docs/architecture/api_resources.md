---
type: explanation
audience: contributor
verified: 2026-11-25
product_version: 0.90.0
executable: false
---

# API resources: fleets, their access and the run verbs

> Read this when you need the HTTP route that creates or changes a fleet, or the run verb a fleet's tool calls. Parent: [`README.md`](./README.md) · Wire types live in `af_wire` and `afd_api_wire`; routes in `rustd/crates/daemon/afd_http/src/route/`.

## What it is

Two kinds of caller change a fleet.
A person (or their API key) uses the person routes under a workspace.
A running fleet uses the run verbs, which its tools call through the runner and which are fenced to that one run.

| Prefix | Path | Caller |
|---|---|---|
| `W` | `/v1/workspaces/{workspace_id}` | a person or an API key |
| `F` | `W/fleets/{fleet_id}` | a person or an API key |
| `L` | `/v1/runners/me/runs/{run_id}` | a runner, for one run it holds |

Every identifier this system mints is a UUIDv7.
The committed OpenAPI document, `public/openapi.json`, is generated from the code and lists every route; this page explains the fleet routes and run verbs.

## Why it exists

A fleet is created by its first message and grows by asking: it adds its own schedules and triggers and requests its own access.
The person routes let a person read, steer, approve and remove; the run verbs let the fleet ask.
Keeping both on one page shows which side may do what.

## How it behaves

### Authorization

Person routes authorize through workspace membership.
A browser session, a CLI credential and an API key reach the same workspaces with the same role.
An API key acts as the person who created it (`docs/AUTH.md` §One person, three credentials).

Fleet reads need `fleet:read`, writes need `fleet:write`, and deleting a fleet needs `fleet:admin`.
Schedules take `schedule:read` and `schedule:write`; grants take `grant:read` and `grant:write`.

Four writes need a signed-in person, never an API key.
They approve or deny an access card, revoke a grant, open a fleet's network, or edit a task's statements.
An API key on one of them gets `403 UZ-AUTH-001`, and nothing changes (`afd_http/src/auth/person.rs`).

Access is checked again on every read, write and stream reconnect.

### Example: creating a fleet

The example omits authorization headers. The body names no model, so the fleet takes the workspace's selected model.

```http
POST /v1/workspaces/0199a801-1000-7000-8000-000000000001/fleets
Content-Type: application/json

{"message":"Watch failed checkout deployments.","operation_id":"0199a801-1000-7000-8000-000000000002"}
```

```text
201 Created
{
  "fleet": {
    "id": "0199a801-1000-7000-8000-000000000003",
    "name": "fleet-000000000003",
    "status": "active",
    "model_ref": "<varies>",
    "http_egress": "restricted",
    "package_domains": false,
    "schedules": [], "triggers": [], "grants": [],
    …
  },
  "accepted": {"turn_id": "<varies>", "disposition": "started"},
  "replayed": false
}
```

With no `name`, the name is `fleet-` and the last 12 hex digits of the fleet id.
Sending the same body with the same `operation_id` again answers `200` with the same fleet and `"replayed": true`.

### Shared wire rules

| Topic | Rule |
|---|---|
| Unknown fields | JSON requests refuse them |
| Numbers as strings | money, message sequences, fences and event counts; spend uses `Nanos`, balances `SignedNanos` |
| Times | RFC 3339 instants in UTC, millisecond precision |
| Paging | `limit` and `starting_after`; default 50, at most 100; a page is `{items, total: null, next_cursor}` |
| Versions | `GET F` returns a strong entity tag (ETag) in the `ETag` header and the `etag` field; compression may weaken the header, so clients match the body's tag |
| Conditional writes | every `PATCH` and `DELETE F` sends the strong tag in `If-Match` |
| Retry keys | Put `operation_id` in the request body. `POST W/fleets` requires it. `POST F/messages` accepts it for safe retries. |

For `POST W/fleets`, the daemon checks access before looking up the original request for that person and workspace.
The [configuration](./config_reference.md) sets the retry window with `[fleet.create] replay_window_hours`, which defaults to 24 hours.

Reusing the key with a different body returns `409 UZ-FLEET-004`.
Retrying after someone deletes the fleet returns `410 UZ-FLEET-006` while the receipt is valid.

Every message is 1 to 1,048,576 characters (`af_validate::TEXT_MAX_CHARS`); a longer one is refused `UZ-REQ-004`.
A body carrying one text may be up to `TEXT_BODY_BYTES_MAX` bytes (`afd_http/src/handler/setup_input.rs`).
A run carrying that text reaches its runner in one frame of at most 32 MiB.

### Types

`public/openapi.json` carries every field and enum of `Fleet`, `Grant`, `Trigger` and `Schedule`. These rules are what a schema does not say.

Both network toggles start off: `http_egress` is `restricted` and `package_domains` is `false`.
`budget_used_nanos` is what the fleet's runs have spent, never a cap ([billing](./billing.md)).

A name is 1 to 64 bytes of lowercase ASCII letters, digits and hyphens, unique in its workspace.
A taken name is `409 UZ-AGT-006` with nothing written.
`GET W/fleets?name=<name>` answers that one fleet, archived included, or no item; the dashboard's and the command line's `@name` use it.

A deny is stored as a `revoked` grant, and `scope` is set for GitHub only.
A webhook trigger's `url` is `/v1/webhooks/{fleet_id}/{source}`.
A schedule's `next_run_at` is set only when its `run_state` is `scheduled`.

### Fleet routes

`public/openapi.json` lists each route with its body, scope and failures. The rules below are what it leaves to this page.

`POST W/fleets` writes the fleet, its thread and its first turn in one transaction.
With no usable model it answers `409 UZ-FLEET-005` and writes nothing.
[Data flow](./data_flow.md) owns the create transaction and its recovery.

`POST W/approvals/{gate_id}/{decision}` takes `approve`, `deny` or `answer`; approve and deny need a person.
`W/secrets`, `W/turns` and `W/turns/stream` also stand.

`PATCH F` needs `If-Match` and at least one field of `{status: "archived", name, model_ref, http_egress, package_domains}`.
A model change writes one `model_changed` turn.
An archived fleet refuses the edit with `409 UZ-AGT-020`.

`DELETE F` removes the fleet and its history in any status, and cannot be undone.
It needs `fleet:admin` and `If-Match`; to keep the history, set `status` to `archived` instead.
A deleted fleet takes its turns, runs, approvals, grants, keys and memory with it.

A person's text can join the current chat run if it belongs to the same conversation and no earlier message blocks it.
When `POST F/messages` returns `disposition: folded`, use `folded_into_turn_id` to find the turn that will answer.

A message with an image keeps its own turn.
A durable task never folds a new chat message into its run.
A message behind a task-bound message waits in the queue.

To retry `POST F/messages`, keep the sender, message and `operation_id` the same.
Changing the sender or text under that key returns `409 UZ-AGT-016`.
Omitting the key creates a new message on every request.

`PATCH F/schedules/{id}` needs `If-Match`, and an `override` body is a `400`.
`DELETE F/triggers/{id}` makes the trigger's webhook URL answer `404`.
`DELETE F/integration-grants/{id}` needs a person, and a live run keeps what it was issued ([access](./user_flow.md#access)).

A task statement edit through `PATCH F/durable_tasks/{id}` needs a person and raises the generation by 1.
A stale tag is `412 UZ-DT-013`.
Task reads answer `private, no-store` for the list and `private, no-cache` with `If-None-Match` support for one task.

### Run verbs

Each verb is fenced to its run and carries the run's `fencing_token`.
A refusal returns to the model as a tool result of the form `[kind] sentence`, and the run continues.
`public/openapi.json` lists each verb's input and refusals; the table names the tool that calls it.

| Verb | Called by |
|---|---|
| `POST L/access` | `request_access` |
| `POST L/triggers`, `GET L/triggers`, `DELETE L/triggers/{id}` | `trigger_add`, `trigger_list`, `trigger_remove` |
| `L/schedules`, `L/schedules/{id}` and `L/schedules/{id}/runs` | Managed schedules and their run history |
| `POST L/timers`, `GET L/timers` and `DELETE L/timers/{timer_id}` | The `schedule` tool creates, lists and cancels the fleet's own timers. |
| `POST L/messages` | `message`, a line to the held turn's thread |
| `POST L/steers` | `fleet_steer`, work put on another fleet in the workspace; a resend answers the first turn |
| `GET L/fleets`, `GET L/fleets/{fleet_id}/turns` | `fleet_activity`, reading other fleets |
| `POST L/items` | none; the runner records finished calls |
| `POST L/durable_tasks/bindings` | `task_start`, `task_input` |

`POST L/access` ends the run waiting on a card, as a run's question does.
The other `L/durable_tasks/*` verbs (decisions, inputs, effects and checkpoints) belong to [durable tasks](./durable_tasks.md).
The runner's stream, renewals, folds and reports are not HTTP verbs; [runner protocol](./runner_protocol.md) owns them.

### Errors

Every failure is `application/problem+json`: `{docs_uri, title, detail, error_code, request_id, user_message?}`.
A 409 adds `current_state`, and a 412 adds the current `etag`.
An oversized body is `413 UZ-REQ-002`.

Validation detail names the field and never echoes private message content.

The registry in `rustd/crates/foundation/af_core/src/error_code/` owns each code, and `public/openapi.json` lists the codes each route returns.
A missing `If-Match` is `428 UZ-FLEET-003`, a stale one `412 UZ-FLEET-002`, and a person-only write by an API key `403 UZ-AUTH-001`.

## Limits

- **A create key expires.** After the replay window, a repeated create makes a second fleet, so read `GET W/fleets` before resending.
- **A revoked grant does not reach into a live run.** See [access](./user_flow.md#access) for what the run keeps.

## Related pages

- [User flow](./user_flow.md): what a fleet is
- [Data flow](./data_flow.md): the create transaction and recovery
- [Connectors](./connectors.md): grants and triggers
- [Durable tasks](./durable_tasks.md): task verbs and reads
- [Runner protocol](./runner_protocol.md): the runner connection
- [`../AUTH.md`](../AUTH.md): scopes and tokens
