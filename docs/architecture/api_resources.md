---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# Workspace and runner API routes

Choose the route by caller. A person manages a fleet through workspace routes.
A runner can act only on a run it holds.

## What it is

Use these prefixes to read the route examples.
A run verb is a request the runner makes on behalf of a fleet, such as asking for access.

| Prefix | Path | Caller |
|---|---|---|
| `W` | `/v1/workspaces/{workspace_id}` | a person or an API key |
| `F` | `W/fleets/{fleet_id}` | a person or an API key |
| `L` | `/v1/runners/me/runs/{run_id}` | a runner, for one run it holds |

The daemon creates version 7 universally unique identifiers (UUIDv7).
The [OpenAPI description](../../public/openapi.json) lists routes, request bodies, permissions and errors.

Find request and response types in `af_wire` and `afd_api_wire`.
The route definitions live in `rustd/crates/daemon/afd_http/src/route/`.

## Why it exists

Your first message creates a fleet.
The fleet can add schedules and triggers and ask for access during a run.
You can review its work, steer it, approve requests and remove access through workspace routes.

## How it behaves

### Authorization

The daemon checks workspace membership on each read, write and stream reconnect.
Your browser session, command-line interface (CLI) credential and API key have the same workspace role.
An API key acts as its creator (see “One person, two credential classes” in `docs/AUTH.md`).

Fleet reads and the workspace list need `fleet:read`, writes need `fleet:write`, and deleting a fleet needs `fleet:admin`.
Schedules use `schedule:read` and `schedule:write`.

Effective access and per-fleet restrictions use `access:read` and `access:write`.
Lifting a restriction (`DELETE F/access-restrictions/{id}`) uses `approval:resolve`.
Checkout repositories use `fleet:read` and `fleet:write`.

### Example: creating a fleet

The example omits authorization headers. Without `model_ref`, the daemon uses the [account’s selected model](models.md) or the platform default.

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
    "http_egress": "public",
    "package_domains": false,
    "schedules": [], "triggers": [], "access_restrictions": [], "repositories": [],
    …
  },
  "accepted": {"turn_id": "<varies>", "disposition": "started"},
  "replayed": false
}
```

If you omit `name`, the daemon joins `fleet-` to the last 12 hexadecimal digits of the fleet ID.
Retry the same body with the same `operation_id` within the retry window.
The daemon returns `200` with the original fleet and `"replayed": true`.

### Shared wire rules

| Topic | Rule |
|---|---|
| Unknown fields | The daemon rejects unknown fields in JSON requests. |
| Numbers as strings | Send money, message sequences, fences and event counts as strings. Spending uses `Nanos` and balances use `SignedNanos`. |
| Times | Use RFC 3339 timestamps in UTC with millisecond precision. |
| Paging | Use `limit` and `starting_after`. The default page size is 50 and the maximum is 100. Each page has the shape `{items, total: null, next_cursor}`. A page of schedules or timers also ends once its messages pass 1 MiB. |
| Versions | `GET F` returns a strong entity tag (ETag) in the `ETag` header and the `etag` field. Use the body's tag because compression can weaken the header. |
| Conditional writes | Send the strong tag in `If-Match` for every `PATCH` and `DELETE F`. |
| Retry keys | Put `operation_id` in the request body. `POST W/fleets` requires it. `POST F/messages` accepts it for safe retries. |

For `POST W/fleets`, the daemon checks access before looking up the original request for that person and workspace.
The retry window is 24 hours (`AU09` in the [configuration reference](./config_reference.md)).

Reusing the key with a different body returns `409 UZ-FLEET-004`.
Retrying after someone deletes the fleet returns `410 UZ-FLEET-006` while the receipt is valid.

Keep each text-only message between 1 and 1,048,576 characters (`af_validate::TEXT_MAX_CHARS`).
You can leave `message` empty if you attach files or pass existing `upload_ids` to `POST F/messages`.
The daemon rejects longer messages with `UZ-REQ-004`.

`POST W/fleets` and `POST F/messages` accept `application/json` or `multipart/form-data`.

Start a multipart body with a JSON `request` part containing a UUIDv7 `operation_id`.
The entire part must fit within `TEXT_BODY_BYTES_MAX` bytes.
Zero or more `file` parts follow, up to 20 MiB each (`413 UZ-REQ-002` on overflow).

The daemon stores each file sequentially in private object storage before reading the next.
Deployments without object storage reject files with `503 UZ-AGT-028` while still accepting text requests.
`GET F/messages`, `GET F/turns/{turn_id}`, and `PATCH F/turns/{turn_id}` return `uploads: [{id, name, media_type, size_bytes}]` on `TurnDetail`.

`GET F/turns/{turn_id}/uploads/{upload_id}/download` requires current `fleet:read` access.
Use the upload ID from the same turn.

For generated files, check the settled turn’s `artifacts` array.
Each entry includes `id`, `reference`, `size_bytes`, `sha256`, `available` and transfer progress (`state`, `received_bytes`).

Use `GET F/turns/{turn_id}/artifacts/{artifact_id}/download` with current `fleet:read` access.
The reference matches a link in the answer. It is never a download parameter.

The Postgres index limits each reference to 2,668 bytes.
The answer names each linked file whose path is longer, and says that it was not delivered.

Both endpoints accept a single byte range, returning 206 or 416.

With current `fleet:write` access, send `PATCH` to the generated file URL with the JSON string `"cancel"` or `"retry"`. A successful change returns 204. Retry resumes an interrupted transfer from the last confirmed offset.

The daemon checks the turn, fleet and workspace before reading private storage.
It verifies the byte length and SHA-256 digest before returning the attachment as `application/octet-stream`.

A missing turn or mismatched upload returns 404.
Missing or corrupt bytes for a committed upload return 503.

The response is private and uncached.
The caller never receives a storage URL.

A JSON request body containing one text can use up to `TEXT_BODY_BYTES_MAX` bytes (`afd_http/src/handler/setup_input.rs`).
The runner receives the run and its text in one frame of at most 32 MiB.

### Types

`public/openapi.json` lists all fields and allowed values for `Fleet`, `AccessEntry`, `FleetRepository`, `Trigger`, and `Schedule`.

New fleets start with public internet access enabled.
The daemon sets `http_egress` to `public` and `package_domains` to `false`.
`budget_used_nanos` tracks [spending](./billing.md) across runs and sets no limit.

Choose a fleet name unique in its workspace.
Use 1 to 64 bytes of lowercase ASCII letters, digits and hyphens.
If the name is taken, the daemon returns `409 UZ-AGT-006` without saving changes.

The dashboard and CLI use `GET W/fleets?name=<name>` to resolve `@name`.
The search returns one matching fleet, even if archived, or an empty list.

Per-fleet access opt-outs live in `fleet.access_restrictions`.
Checkout repositories live in `fleet.repositories` with no approval cards.

Webhook triggers use `/v1/webhooks/{fleet_id}/{source}` as their `url`.
A schedule has a `next_run_at` value only when its `run_state` is `scheduled`.

### Fleet routes

`POST W/fleets` writes the fleet, its thread and its first turn in one transaction for text-only requests.

For a request with attachments, the daemon first saves the fleet, thread and retry receipt.
It then stores the files one at a time before accepting the first turn.
Retrying an interrupted creation with the same `operation_id` reuses the fleet and finishes the first turn.

If no model is available, the daemon returns `409 UZ-FLEET-005` and saves nothing.
[Data flow](./data_flow.md) explains how to recover after an interrupted request.

`POST W/approvals/{gate_id}/{decision}` accepts `approve`, `deny` or `answer`.
Approving or denying needs `approval:resolve`.
The workspace also exposes `W/secrets`, `W/turns` and `W/turns/stream`.

Send `If-Match` with `PATCH F`.
Include at least one of `status` (`"archived"`), `name`, `model_ref`, `reasoning_effort`, `http_egress` or `package_domains`.
An archived fleet refuses the edit with `409 UZ-AGT-020`.

Changing models records a `model_changed` turn and clears the previous effort unless you supply a new one.
To clear the override without changing models, send `{"reasoning_effort":"default"}`.
See [model settings](./models.md) for how the daemon handles an unavailable level.

To keep the fleet's history, set `status` to `archived`.
`DELETE F` requires `fleet:admin` and `If-Match`, even for an archived fleet.

**Deletion is permanent.** The daemon removes the transcript, active runs, approvals, restrictions, repository settings, triggers and memory.
[Settled runs and usage records remain](postgres_schemas.md#deletion-matrix).

When you address another fleet, send `POST F/messages` to the recipient with the originating fleet's ID in `reply_to_fleet_id`.
Both fleets must be active in the same workspace.
The recipient's successful answer wakes the originating fleet.

For a direct message, omit `reply_to_fleet_id`.
A person's text can join the current chat run if it belongs to the same conversation and no earlier message blocks it.
When `POST F/messages` returns `disposition: folded`, use `folded_into_turn_id` to find the turn that will answer.

A message with uploaded files keeps its own turn.
New chat messages never join a durable task's run.
If an earlier message belongs to a task, the new message waits in the queue.

To retry `POST F/messages`, keep the sender, message, files, `reply_to_fleet_id` and `operation_id` the same.
Changing the sender or text under that key returns `409 UZ-AGT-016`.
Omitting the key creates a new message on every request.

`PATCH F/schedules/{id}` requires `If-Match` and returns `400` for an `override` body.
After `DELETE F/triggers/{id}`, the trigger's webhook URL returns `404`.

`POST F/access-restrictions` blocks a fleet from using an account app, a workspace secret tied to a host or an MCP server.
`DELETE F/access-restrictions/{id}` lifts the restriction and atomically approves any open `access_restore` card.

A live run [keeps the access it already has](./user_flow.md#access).
`GET F/repositories`, `POST F/repositories`, and `DELETE F/repositories/{id}` manage plain checkout repositories (`github`, `gitlab`).

`PATCH F/durable_tasks/{id}` edits task statements.
Each edit increases the generation by 1.
A stale tag returns `412 UZ-DT-013`.

The task list sets `private, no-store`.
A single task sets `private, no-cache` and supports `If-None-Match`.

`GET F/durable_tasks/{id}/files` returns a sorted page (`items`, `total`, `next_cursor`) of workspace files from the task's latest committed checkpoint (`total: null` when no readable checkpoint exists).
The endpoint never returns private `history_objects`.
`GET F/durable_tasks/{id}/files/download?path=...` verifies and streams one regular file with single-range (`206`/`416`) support and `private, no-store` attachment headers.

On the runner plane, `GET L/durable_tasks/{id}/files` and `GET L/durable_tasks/{id}/files/download` expose the same read-only checkpoint view under the run's fence.

### Run verbs

Each request carries the current run's `fencing_token` and applies only to that run.
If the daemon refuses the request, the model receives a tool result in the form `[kind] sentence` and the run continues.
`public/openapi.json` lists the inputs and possible refusals for each verb.

| Verb | Called by |
|---|---|
| `POST L/access` | `request_access` |
| `POST L/triggers`, `GET L/triggers`, `DELETE L/triggers/{id}` | `trigger_add`, `trigger_list`, `trigger_remove` |
| `L/schedules`, `L/schedules/{id}` and `L/schedules/{id}/runs` | Managed schedules and their run history |
| `POST L/timers`, `GET L/timers` and `DELETE L/timers/{timer_id}` | The `schedule` tool creates, lists and cancels the fleet's own timers. |
| `POST L/messages` | `message` posts a line to the current turn's thread. |
| `POST L/steers` | `fleet_steer` requires an intent. Admitted work returns a turn ID that retries reuse. An acknowledgment or unchanged exchange returns only a receipt. |
| `GET L/fleets`, `GET L/fleets/{fleet_id}/turns` | `fleet_activity` reads other fleets' activity. |
| `POST L/items` | The runner records finished calls directly. |
| `POST L/durable_tasks/bindings` | `task_start`, `task_input` |

When `POST L/access` opens an approval card, the run ends and waits for a decision, just as it would for a question.
[Durable tasks](./durable_tasks.md) covers the other `L/durable_tasks/*` verbs for decisions, inputs, effects and checkpoints.
The [runner stream](./runner_protocol.md) carries host heartbeats, folded messages and reports over HTTP/3 or HTTP/2.

### Errors

Every failure returns `application/problem+json` with `{docs_uri, title, detail, error_code, request_id, user_message?}`.
A 409 adds `current_state`, and a 412 adds the current `etag`.
An oversized body is `413 UZ-REQ-002`.

Validation detail names the field and never echoes private message content.

Find the error registry in `rustd/crates/foundation/af_core/src/error_code/` and each route's error codes in `public/openapi.json`.

A missing `If-Match` returns `428 UZ-FLEET-003`.
A stale tag on a fleet edit returns `412 UZ-FLEET-002`.

## Limits

- **Creation keys expire.** After the retry window, resending a creation request can create another fleet. Check `GET W/fleets` first.
- **Revocation affects future runs.** See [access](./user_flow.md#access) for what a live run keeps.

## Related pages

- [User flow](./user_flow.md) explains what a fleet does.
- [Data flow](./data_flow.md) covers fleet creation and recovery.
- [Apps](./apps.md) explains connected apps and triggers.
- [Durable tasks](./durable_tasks.md) covers task verbs and reads.
- [Runner protocol](./runner_protocol.md) describes the runner connection.
- [`../AUTH.md`](../AUTH.md) covers scopes and tokens.
