---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# Data flow

If a Slack thread has no reply, check intake, completion and delivery in that order.
Each step leaves a separate record in Postgres.

## What it is

Each new input the daemon admits creates a **turn** in `loops.active_turns`.
A **lane** queues turns for one chat, durable task or subagent.
Each **attempt** is one run that tries to answer a turn.

When the work finishes, `agentsfleetd` moves the turn to `loops.done_turns` with the same ID.
It records the report, usage and any reply it owes in one transaction.
For Slack, look for the matching `loops.done_app_turns` row to check delivery.

| Question | Answer |
|---|---|
| Where does every input go? | The producer writes a row in `loops.active_turns`. |
| How is a retried input kept from running twice? | Each row is unique on `(producer, producer_key)`, and a repeat returns the first turn |
| How many runs can a fleet have at once? | One run per lane. A chat, a durable task and a subagent can run at the same time. |
| What carries the wake-ups? | Core NATS, the message bus; a lost signal costs latency, never work |
| What happens to a person's message sent while a run is live? | Eligible text can join a live chat run. Attachments and messages addressed to another fleet need a separate run. |
| What happens when a run asks a person something? | The turn settles `waiting`, and the person's answer writes a new turn |
| How does an answer reach Slack? | The report writes a `loops.done_app_turns` row, and the outbound worker posts it |
| Can the live view lose frames? | Yes; the client backfills from the turns list |

The [thread model](thread_model.md) describes the columns in each table.

## Why it exists

A producer is the source of a turn, such as a Slack mention or a schedule.
Every producer writes the same kind of row, so the scheduler can assign work the same way regardless of its source.
The producer only hears that the daemon accepted the turn after [Postgres commits the row](datastore_scaling.md).

The daemon uses Core NATS to alert workers and viewers to changes.
If they miss an alert, they can recover the work and its recorded outcome from Postgres.

## How it behaves

### The path in one picture

```text
Producer      agentsfleetd                 Postgres               Runner      Viewer
   |-- input -->|                              |                     |           |
   |            |-- queued turn -------------->|                     |           |
   |<- accepted-|   commit                     |                     |           |
   |            |-- wake on NATS (best effort) |                     |           |
   |            |-- assign: fence + open turn->|                     |           |
   |            |-- run row ------------------>|                     |           |
   |            |-- Down::Run ---------------------------------------->|           |
   |            |<-- live activity ------------------------------------|           |
   |            |-- frames on NATS ------------------------------------------------>|
   |            |<-- report -------------------------------------------|           |
   |            |-- usage, answer, settle,     |                     |           |
   |            |   release, delivery -------->|  one transaction    |           |
   |            |-- turn_complete ------------------------------------------------->|
   |            |-- delivery ping -> outbound worker -> Slack thread                |
```

Turn assignment stays event-driven (woken by a thread wake, a bus gap or reconnect, or a runner gaining free slots).
Scheduled crons, agent sleep timers, and on-demand liveness sweeps run through PostgreSQL `loops.timers` and `TimerDispatcher` (zero-idle-poll exact `MIN(fire_at)` sleep plus `af.timers.wake` hints).

### Create and recovery

Creating a fleet requires `fleet:write`.
Send `POST /v1/workspaces/{workspace_id}/fleets` with a new `operation_id` and a message, files or both.
You can also set the name, model, [reasoning effort](models.md#choosing-reasoning-effort) and repositories.

For a text request without repositories, `afd_fleet_lifecycle` writes four records in one transaction.

1. The replay receipt, keyed by `operation_id` under `<workspace>:fleet:create:<person>`. It comes first, so two callers with one key create one fleet.
2. The `fleet.fleets` row, `active`, with its name, its resolved `model_ref`, `http_egress` set to `public` and `package_domains` off.
3. The `loops.threads` row, whose ID is the fleet's ID.
4. Turn 1, `queued`, with actor `steer:<person>` and no reply destination.

After the commit, the daemon wakes the lane and tells the workspace about the new fleet.
The caller receives HTTP 201 with the fleet and `accepted: {turn_id, disposition}`.

| Call | Answer | Rows written |
|---|---|---|
| A first call | 201, `replayed: false` | The receipt, fleet, thread and turn 1 |
| Same caller, `operation_id` and request | 200, same fleet and turn, `replayed: true` | None |
| Same caller and `operation_id`, changed request | 409 `UZ-FLEET-004` | None |
| Same `operation_id` after the fleet is deleted | 410 `UZ-FLEET-006` | None |
| No usable model | 409 `UZ-FLEET-005` | None |
| A name the workspace already holds | 409 `UZ-AGT-006` | None |

When retrying, keep the original files, model, effort and repository choices.
If you change the request, use a new operation ID. Check for the original fleet first if you lost the receipt.

For platform models, the daemon [checks the balance](billing.md#when-the-balance-runs-out) at assignment.
Insufficient credit blocks the turn with `balance_exhausted` and leaves the fleet `active`.
If the daemon stops after the commit, another daemon can still find the queued turn.

To archive a fleet, use `PATCH` with `{status: "archived"}`, the current `If-Match` tag and `fleet:write`.
A stale tag returns HTTP 412.
Archiving cancels pending cards and prevents new runs while keeping history readable.

`DELETE` requires `fleet:admin` and works in any status.
It releases live work and purges the fleet.
See [API resources](api_resources.md) for naming rules and request formats.

### Intake

For a missing Slack reply, find the `slack_mention` row using the Slack team and event IDs.
The reply destination on that turn tells the worker which thread should receive the answer.

| Producer | Route | Actor | Dedup key | Reply destination |
|---|---|---|---|---|
| `steer` (person) | `POST …/fleets/{fleet_id}/messages` | `steer:<user>` | `<fleet_id>:<operation_id>` | Optional `reply_to_fleet_id` for a dashboard address |
| `steer` (addressed answer) | Recipient's successful report | `fleet:<recipient_fleet_id>` | `addressed-reply:<root_turn_id>` | None |
| `steer` (fleet) | `fleet_steer` run verb | `fleet:<sender_fleet_id>` | Target, sender turn and a digest of the text | Copied from the sender's turn |
| `webhook` | `POST /v1/webhooks/{fleet_id}/{source}` | `webhook:<source>` | `{fleet}:{source}:{event_id}` | None |
| `webhook_app` | `POST /v1/apps/github/events` | `github-app` | `{fleet}:github:{event_id}` | None |
| `schedule_fire` | Native PostgreSQL `TimerDispatcher` (`loops.timers`) | `cron:<schedule_id>` | `{fleet}:{schedule}:{fire_count}`; a `once` schedule uses a fixed word | None |
| `timer_fire` | Native PostgreSQL `TimerDispatcher` (`loops.timers`) | `timer:<timer_id>` | `timer:{timer_id}:{fired_count}` | None |
| `question_answer` | Approve, Deny or an answer on a card | `continuation:<waiting_turn_id>` | The card's action | Inherited from the waiting turn |
| `durable_task_continuation` | A task's start, input, completion or wake | `durable_task:<task_id>` | Task, generation and wake | None |
| `durable_task_report` | Any task stop (`done`, `blocked`, `paused`, `cancelled`, question) | `durable_task_report:<task_id>` | `<task_id>:<generation>` | Copied from the task's origin |
| `slack_mention` | `POST /v1/apps/slack/events` | `slack:<team_id>:<user>` | `<team_id>:<event_id>` | The Slack thread |
| `subagent_invoke` | Runner `invoke_subagent` verb | `subagent:<parent_run_id>` | `<parent_run_id>:<operation_id>` | Parent lane inbox |
| `subagent_message` | Runner `send_message` verb | `subagent:<sender_lane_id>` | `<target_lane_id>:<operation_id>` | None |

A turn keeps its row ID across reassignments and retries.
The actor identifies who sent it for the fleet's instructions and history filters.
The run loop follows the same steps for every actor.

A person's message returns HTTP 202 with `{turn_id, disposition}`.
The disposition tells the sender what happens next.

- `started` means the message starts a run.
- `folded` means it joins a live run.
  `folded_into_turn_id` identifies the turn that started that run.
- `queued` means the message waits its turn.

A message sent by another fleet gets no disposition and always runs separately.

When a task asks a question, the answer belongs to the turn that asked it.
In one transaction the daemon records the task's stop notification as complete and queues any app delivery.
Replaying the report keeps the existing question and delivery.

Webhook routes verify signatures and ignore the `Authorization` header.
A webhook's `event_id` is the SHA-256 hash of the signed body, or the Svix delivery ID for `svix-v1`.
[Apps](apps.md#github-app-from-install-to-a-routed-event) explains how the daemon finds the fleets for a GitHub App event.

For [rejected deliveries](https://docs.agentsfleet.net/api-reference/error-codes#UZ-WH-020), `UZ-WH-020` indicates a configuration problem.
`UZ-WH-010` indicates a bad signature and `UZ-WH-011` a stale timestamp.

`/v1/webhooks/` and `/v1/apps/{provider}/events` carry customer events only.
Clerk sends the sign-up events that [create tenants](../AUTH.md) to `POST /v1/auth/identity-events/clerk`.

### Schedules

PostgreSQL (`loops.timers`) and `agentsfleetd`'s `TimerDispatcher` own the clock with no external scheduler.
`agentsfleetd` creates, edits, pauses and deletes each `fleet.schedules` row and its backing `loops.timers` row in one transaction.

- A person creates a schedule through the API or command line (`source` is `api`).
  A fleet creates its own schedules through runner schedule verbs (`source` is `fleet`) and can edit only its own.
- A fleet holds as many schedules as it is given; nothing caps them per fleet.
- Each runner write must prove the run still owns the lane.
  A stale run gets `UZ-RUN-005` and changes nothing.

When `exact_timing = false`, each cron boundary adds deterministic Blake3 jitter in `0..min(interval/4, 60s)`.
After downtime, `TimerDispatcher` jumps to the next future boundary instead of replaying missed ticks.

**Run now** uses the same producer for people and fleets.
Its `run:<turn_id>` key stops a reassigned run from firing it twice.

A `once` schedule ends after one fire, and a bounded schedule ends when `fired_count >= max_iterations`.
The daemon stamps `fired_at` atomically.
When a durable task ends, the daemon cancels its non-daemon (`daemon = false`) timers.

Deleting a fleet locks the fleet row `FOR UPDATE` from `If-Match` through purge.
Postgres cascades and deletes all `fleet.schedules` and `loops.timers` rows in the same transaction.

### Assignment and the fence

1. Skip a runner whose isolation check is degraded or unreadable ([assigned policy](runner_fleet.md#assigned-policy-and-capability)).
2. Read each eligible active fleet's oldest unsettled turn through `idx_turns_thread_id_sequence_unsettled`.
3. Order the candidates by [placement](runner_fleet.md#placement); [scaling](scaling.md#assignment-cost) sets how many a pass tries.
4. Lock the fleet's `loops.threads` row and its oldest turn with `SKIP LOCKED`. A locked oldest turn blocks the turns behind it.
5. In one statement, raise the thread's `fencing_token`, stamp it on the turn as `run_fence`, and open the turn (`received`). The same statement expires a lapsed prior run.
6. Resolve the payer's balance. An empty wallet settles the turn `balance_exhausted` with no run.
7. Build the run's policy from the fleet row and its approved grants, then insert the `loops.runs` row under the new fence.
8. Push `Down::Run` on the runner's stream ([runner protocol](runner_protocol.md)).

Only assignment writes `fencing_token`, so each `loops.threads` lane (chat or active task) holds at most one active attempt.
If a runner disappears, its turn stays open until the run expires.
The next assignment retries the same turn under a higher fence and keeps the same billing IDs.

The daemon builds a fresh policy on every assignment.
A model change, setting or grant takes effect on the next run.

### Reports and folded messages

The runner reports when the run ends.
The daemon checks ownership of the host, thread, run and turn before accepting the report.
It then makes three changes in one transaction.

- It records any [usage](billing.md) not yet settled by earlier `Up::UsageReport` frames.
- It saves the answer, the turn's final status and the thread's `resume_context`.
- It releases the thread and queues any reply the fleet owes.

A repeated report confirms the first result without a second charge.
A report from a replaced run returns `UZ-RUN-005` and changes nothing.
If the transaction fails, the turn stays open.

A person's follow-up can join a live chat run in the same conversation.
A task run never takes chat messages.
If the chat lane is idle and nothing is waiting ahead, the follow-up can start its own run alongside the task.

Before the next model call, the chat run checks later messages with the same reply destination in order.
It can take a person's text, an eligible Slack mention or a task stop report.
It skips task continuations.

The run stops taking extra input at the first message that needs a separate run.
Messages with `uploads` or `reply_to_fleet_id` in `request_json` need a separate run.
Webhooks, scheduled events and answers on cards do too.

On multipart `POST …/fleets` or `POST …/fleets/{fleet_id}/messages`, the daemon verifies each file's media type and Secure Hash Algorithm 256-bit (SHA-256) digest.
It writes raw bytes create-only over Transport Layer Security (TLS) into the private Cloudflare R2 bucket using Server-Side Encryption (SSE-S3) behind `fleet.uploads`.

The daemon admits the turn naming the stored upload identifiers.
At run issue, it creates fleet-scoped signed links so the runner verifies and places each file under `/workspace/.agentsfleet/uploads/<upload_id>/<name>`.

When the run succeeds, each extra turn the model read gets the run's answer.
A message the run claimed but the model never read stays in the queue for a later run.

### Waiting on a person

A question or a new [access request](user_flow.md#access) opens a card and leaves the turn in `waiting`.
The fleet can handle other turns while it waits.

An existing connection alone does not grant a fleet access. The runner handles `request_access` according to the fleet’s permissions.

- If the fleet already has access, the run continues without a card.
- If an earlier request is pending, the run continues without the resource. The earlier card stays open.
- If the resource is restricted and the daemon opens a new card, a person can approve or deny the request.

A person’s answer or access decision creates a new `question_answer` turn.
The actor is `continuation:<waiting_turn_id>`, and `resumes_turn_id` points back to the question.
The original turn stays closed.

Nothing expires a gate. An unanswered one reads `pending` and stays answerable, however long it waits ([access](user_flow.md#access)).

A person's new chat message or a Stop of the asking turn closes an open question as `archived` and tells open chats with `gate_resolved`. An access card stays open: its grant is a person's to decide.

Waiting durable-task pull request checks aggregate into `fleet.tasks.wait_state` JSONB, waking on failure or when all checks settle. A `wait_recheck` timer, set at [growing intervals](config_reference.md#durable-tasks-and-the-goal-check), commits its claim before calling GitHub outside any transaction (`CNX`).

If the daemon refuses a turn before a runner starts, it closes the turn as `gate_blocked`.
That turn stays closed too.

### Outbound deliveries

For an external reply, such as a Slack post, the report writes a `loops.done_app_turns` row.
The row is unique on `(fleet_id, turn_id)`, so a replayed report owes one delivery.

The outbound worker claims deliveries in order within each `(provider, workspace_id)` pair.
It checks for work at startup, on `af.delivery.wake`, when a delivery finishes or when another worker's claim expires.
It runs no periodic scan.

The worker sets `delivered_at` only after the provider accepts the post.
If Slack accepts an answer but the worker fails before saving that fact, a retry can post the answer twice.
The worker abandons delivery after the last failed attempt or a permanent refusal from the destination.

### Watching a fleet

The browser receives live updates through Server-Sent Events (SSE) at `GET …/fleets/{fleet_id}/turns/stream`.
Each update, or frame, comes from the NATS channel `af.thread.<thread_id>.items`.
NATS keeps no copy of those frames.

```text
Browser            Next.js /live/*            agentsfleetd            NATS
   |-- EventSource -->|                            |                    |
   |  (session cookie)|-- Bearer token ----------->|                    |
   |                  |                            |-- subscribe ------>|
   |<------------------------- hello, catching_up {dropped: 0} --------|
   |<------------------------- frames ------------------------------<--|
   |<------------------------- keep-alive every 15 s ------------------|
   |-- on reconnect or catching_up: GET …/turns?since=<last - 2 s> ---->|
```

The opening `catching_up` notice tells the client to check for changes it missed while NATS connected the subscription.
The server sends it again after a reconnect, a slow reader or a gap in the stream.
The client fetches the turns list and merges results by turn ID.

SSE sequence IDs start again at 0 for each connection.
The server ignores `Last-Event-ID`.
To get the next page of turns, use the server's `next_cursor` instead of building one from a turn ID.

The command-line interface (CLI) opens the stream before posting a message and waits a [limited time](config_reference.md#command-line) for headers.
It buffers early frames until the response identifies the turn, then replays them in order.
The [web app](web_app.md) manages browser retries and keeps track of open streams.

### Tenant isolation

| Layer | How one workspace is kept from another |
|---|---|
| Postgres | `afd_http` checks workspace ownership before every workspace route, and every statement filters by `workspace_id` or `fleet_id`; no row-level security policy exists |
| NATS | Subjects carry the fleet's random thread ID, and every path to a subject passes the ownership check |
| Runner | The runner token authenticates each call, and a run carries one fleet's turn and approved secrets |

## Limits

- Turn assignment waits on wake signals or free runner capacity. `TimerDispatcher` sleeps until `MIN(fire_at)` (or indefinitely when empty) with zero idle polling, relying on `af.timers.wake` and `afd_bus` gap recovery.
- A fleet runs one chat turn at a time. A locked or long-running oldest turn holds chat turns behind it (durable tasks run on their own thread rows).
- A dead runner's turn waits until `MIN(run_expires_at)` expires. The `expiry_reaper` timer enforces this across reconnect supersedes and replica drains ([runner fleet](runner_fleet.md)).
- Deliveries are at least once, so a person can see an answer twice. An abandoned delivery is never retried.
- The live view is best effort. Settled turn rows are the record, and token chunks are not saved.

## Related pages

- [How a person creates and talks to a fleet](user_flow.md)
- [One pull request from start to finish](run_flow.md)
- [Tables for turns, runs, items and deliveries](thread_model.md)
- [How Postgres and NATS divide the work](datastore_scaling.md)
- [Postgres connections and statement limits](concurrency.md)
- [Runner streams, heartbeats and reconnects](runner_protocol.md)
- [How durable tasks continue across runs](durable_tasks.md)
