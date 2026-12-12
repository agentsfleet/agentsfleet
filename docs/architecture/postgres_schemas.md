---
type: reference
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Postgres schemas

> Read this when you add a table or need to know which schema holds one. Parent: [`README.md`](./README.md) · Schema rules: [`.orly/standards/domains/sql.md`](../../.orly/standards/domains/sql.md).

## What it is

This page says which Postgres schema each table lives in, what each table is for, and how tables link and delete.
Each table's columns live only in its file under `rustd/crates/daemon/afd_db/schema/`.

## Why it exists

A new table needs one obvious home and one obvious shape.
Placement, naming and deletion are decided here once, so no two features store the same fact.

## How it behaves

### Rules

The [SQL standard](../../.orly/standards/domains/sql.md) owns every schema rule, from placement (SQL-PLACE) and column names (SQL-FKNAME) to retry keys (SQL-RETRYKEY) and the deletion matrix (SQL-ERASE).
Schema files hold no status or value literals, so a status word is a named constant in Rust.

Constraint names follow one pattern, so a refusal is matched by name (SQL-FKSTATE).
`<table>` is the bare table name, without its schema.

| Object | Name | Example |
|---|---|---|
| Foreign key | `fk_<table>_<column>` | `fk_inbox_lane_id` |
| Composite foreign key | `fk_<table>_<first column>_scope` | `fk_durable_task_items_task_id_scope` |
| Unique | `uq_<table>_<columns>` | `uq_inbox_lane_id_producer_producer_key` |
| Index | `idx_<table>_<columns>` | `idx_messages_fleet_id_created_at_id` |
| Partial index | `idx_<table>_<columns>_<state>` | `idx_lanes_ready_schedule` |
| Check | `ck_<table>_<rule>` | `ck_runners_owner` |
| Trigger | `trg_<table>_<what>` | `trg_history_refuse_update` |

Every foreign-key column gets an index unless it leads another index or unique key.
Postgres indexes neither side of a foreign key on its own, and every `ON DELETE CASCADE` scans the child.

### Files and migrations

One file per table, its whole `CREATE`, and the single `ALTER` exception are in [the project instructions](../../.orly/LOCAL.md) and the SQL standard.
Files apply in foreign-key order from the list in `afd_db/src/migration.rs`.

Four foreign keys close a cycle, each in the later table's file.
They run from `exec.lanes` to `runner.checkpoints`, `fleet.durable_tasks` to `runner.checkpoints`, `fleet.durable_task_items` to `fleet.durable_tasks`, and `model.platform_models` to `model.decision_revisions`.

SQLx's `Migrator` applies the files under a bounded advisory lock and keeps checksums in the `audit` schema, so an edited applied file is refused.

### Runtime SQL

Every static statement is a `.sql` file beside the use case that runs it.
A typed Rust function loads it with `include_str!` and states its parameters, authorization and locks.

One integration test `PREPARE`s every `.sql` file against the rebuilt schema, so a stale column fails before merge.
A domain store takes the caller's connection or transaction; there is no generic repository trait.

### Layout

| Schema | Owns |
|---|---|
| `identity` | Accounts, people, membership, credentials |
| `fleet` | Fleets, their triggers, schedules, approval cards and durable tasks |
| `exec` | Execution lanes (`lanes`), hot turn queue (`inbox`), append-only transcript (`messages`), and run attempts (`attempts`) |
| `thread` | Conversation side-artifacts: tool items, outbound deliveries, compactions, retry receipts, timers, and web call receipts |
| `runner` | Enrolled hosts, host-connection leases (`connections`), warm sandbox parks (`parks`), history, decision calls, and checkpoints |
| `connector` | Outside accounts, channel bindings, fleet-to-service grants |
| `model` | Model catalogue, prices, platform defaults, tenant models |
| `billing` | The wallet and every charge against it |
| `vault` | Encrypted secrets |
| `memory` | Fleet memory, behind its own database role |

### identity

```
 tenants ◀── workspaces
    ▲  ◀── users ◀── cli_credentials
    ▲  ◀── memberships ──▶ users
    ▲  ◀── invites ──▶ users (invited_by / accepted_by)
    ▲  ◀── api_keys
```

| Table | Purpose | Notes |
|---|---|---|
| `tenants` | Billing and ownership root | Immutable; `identity.lock_tenant` locks it for model selection writes |
| `workspaces` | Isolation unit inside a tenant | Immutable; `UNIQUE (id, tenant_id)` for composite references; `identity.lock_lane_storage` (shared workspace + exclusive lane/repo) and `identity.lock_workspace_storage` (exclusive key rotation and Garbage Collection (GC)) |
| `users` | One person, bound to a sign-in subject | Immutable; `identity.lock_user` holds a person against deletion |
| `memberships` | Person to tenant, with a role | Immutable; a role change is a delete and an insert |
| `invites` | An emailed offer to join a tenant | `resolved_at` is NULL while pending |
| `api_keys` | Tenant automation tokens: a digest and a display suffix | Outlive the admin who made them |
| `cli_credentials` | One live command-line login per machine, hash only | |
| `device_sessions` | One command-line device login in flight | No foreign key: a session exists before any user does |

### fleet

```
 identity.workspaces ◀── fleets
 fleet.fleets ◀── triggers, schedules, activity_counters (1:1), exec.lanes,
                  approval_gates ──▶ connector.integration_grants,
                  durable_tasks (1:1 with exec.lanes via fk_durable_tasks_lane) ◀── durable_task_items, durable_task_inputs, durable_task_effects
```

| Table | Purpose | Notes |
|---|---|---|
| `fleets` | The agent a workspace talks to: name, `model_ref`, `http_egress`, `package_domains` | `UNIQUE (workspace_id, name)`; `status` is `active` or `archived`; no instructions column |
| `triggers` | One webhook source, GitHub App subscription or Slack channel that wakes a fleet | `trigger_type` and `source` select the row; `UNIQUE (fleet_id, trigger_type, source)` |
| `schedules` | Recurring or one-time schedules and their time zones | `source` is `api` for a person's schedule and `fleet` for a fleet-owned schedule. The `schedule` tool creates timers directly. |
| `approval_gates` | A card waiting for a person: a run's question or a fleet's access request | No `DELETE` grant; goes only with its fleet |
| `activity_counters` | Dashboard totals for event counts and budget spend | `exec.inbox` triggers count opened turns; `billing.settle_usage_events` batches `budget_used_nanos` and uncounted `attempt_opened` events asynchronously |
| `durable_tasks` | One durable objective, its limits, lifecycle and one exact-head wait | Attached 1:1 to an `exec.lanes` row (`id = lane_id`, `fk_durable_tasks_lane`, `lane_type = 'task'`); `checkpoint_id` points at its recovery generation |
| `durable_task_items` | Immutable interpretation receipts, each with one reply receipt | Survive turn cleanup |
| `durable_task_inputs` | Accepted task input and its consumption order, with one apply receipt | Immutable; unique per task and item, and per task and sequence |
| `durable_task_effects` | A publication's authority, acknowledgement, confirmed commit and private target | Only the acknowledgement and target may change; a purge clears the target |

To investigate a missed build, match `fleet.schedules.id` to `thread.timers.schedule_id`.
Check the active timer's next firing time (`fire_at`) and how often it has fired (`fired_count`).
See [timers and scheduled wakes](./datastore_scaling.md#timers-and-scheduled-wakes) for how the daemon runs the schedule.

`triggers` is a table, because a run adds and removes one row at a time and ingress finds rows by workspace, trigger type and source.
A durable task's accepted plan is its source turn's `plan` column (`exec.inbox` / `exec.messages`), and its retry keys live in `thread.replay_receipts`.

### exec and thread

```
 fleet.fleets ◀── exec.lanes (chat 1:1 id = fleet_id; task 1:1 with fleet.durable_tasks; subagent via parent_lane_id)
 exec.lanes ◀── exec.inbox (hot queue, pruned on settle), exec.messages (append-only transcript),
                runner.parks (1:1 sticky sandbox), thread.compactions (1:1)
 exec.lanes.head_checkpoint_id ──▶ runner.checkpoints;  exec.lanes.active_conn_id ──▶ runner.connections
 exec.attempts ──▶ runner.runners, runner.connections;  exec.attempts ··▶ fleets, lanes, turns: no foreign key
 thread.items ──▶ fleet.fleets;  thread.deliveries ──▶ fleet.fleets;  thread.timers ──▶ fleet.schedules (optional)
 thread.replay_receipts: no foreign keys
```

[Thread model](thread_model.md) owns every column and key of the `exec` and `thread` tables; `exec.messages` and `thread.replay_receipts` are append-only.
After a fleet create's retry window ([API resources](./api_resources.md#shared-wire-rules)), the next claim deletes the expired receipt and files its own (`afd_fleet_lifecycle`'s `replay/sql/expire.sql`).

### runner

```
 runners ◀── connections (host lease, fillfactor = 50), parks (lane affinity, fillfactor = 70), history
 runners ◀── exec.attempts;  connections ◀── exec.attempts (active_conn_id)
 runners ──▶ identity.tenants (NULL for a platform runner)
 checkpoints ──▶ exec.lanes (lane_id NOT NULL);  checkpoints ──▶ checkpoint_bases
 checkpoints, checkpoint_bases ◀── checkpoint_pages, checkpoint_object_refs ──▶ checkpoint_objects
 checkpoints ◀── checkpoint_pins
 checkpoint_purges: no foreign key, written by the object delete trigger
```

| Table | Purpose | Notes |
|---|---|---|
| `runners` | An enrolled host: policy, health, self-test, the facts its latest beats read, and owner | `ck_runners_owner`: `tenant_id` is set exactly when `platform_owned` is false; `uq_runners_tenant_id_host_id` registers a host once per owner |
| `connections` | Active host-connection lease (`lease_expires_at`, `worker_credits`, `closed_at`) | `fillfactor = 50`; one row renewed every 15 s covers all attempts on that host |
| `parks` | Sticky warm sandbox affinity per lane (`lane_id`, `runner_id`, `expires_at`) | `fillfactor = 70`; keeps runner affinity off `exec.lanes` |
| `history` | Append-only runner events | One row per offline episode, keyed by the heartbeat it observed |
| `decision_calls` | A decision call's identity, frozen prices, reservation and usage | Survives deletion of its attempt and turn |
| `decision_payloads` | Private evidence and answers for a call | Fleet deletion removes them; accounting stays |
| `checkpoints` | A lane's capture plan and recoverable generation | Bound directly via `lane_id NOT NULL` to `exec.lanes` (`chat`, `task`, or `subagent`) |
| `checkpoint_heads` | Latest recovery point for a turn | Look up `turn_id`. When present, `head_checkpoint_id` points to the saved checkpoint. |
| `checkpoint_pages` | Immutable manifest pages | Owned by a checkpoint or a base |
| `checkpoint_bases` | A verified repository base kept on its own | Outlives its first task |
| `checkpoint_objects` | Sealed object custody for every checkpoint; each row records its cipher and nonce, never a key | Erasure records a purge |
| `checkpoint_object_refs` | Checkpoint-to-object and base-to-object edges | Immutable; a referenced object is never collected |
| `checkpoint_pins` | A capture's or restore's hold on one checkpoint | `ck_checkpoint_pins_shape` |
| `checkpoint_purges` | Remote-delete custody for a removed object | No owner foreign key |

`idx_attempts_unbilled` lets a runner's retirement refuse a host that still owes an unbilled runtime tail (`delete_runner_if_in_state.sql`).
Run counts per runner are the metric `agentsfleet_runner_runs_total`; no table holds them.

### connector

| Table | Purpose |
|---|---|
| `installs` | An outside account (Slack team, GitHub installation) bound to a workspace; credentials stay in the vault |
| `person_links` | An OAuth-proved Slack person bound to a workspace member; cascades with the install |
| `channels` | The Slack channel that owns a fleet's notices |
| `integration_grants` | A fleet's request for one secret or integration and a person's answer; `UNIQUE (fleet_id, service)` |
| `oauth_nonces` | A connect's single-use state nonce, stored as a digest; spent by `DELETE … RETURNING` |

### model

| Table | Purpose |
|---|---|
| `platform_models` | Curated model identities, context limits and the current decision selection |
| `platform_model_prices` | Prices per prompt-size tier and date range, in integer nanos per million tokens |
| `decision_revisions` | Immutable reviewed decision definitions |
| `revision` | Singleton counter, bumped by every catalogue edit |
| `platform_defaults` | Default model per provider, and the admin workspace holding its key |
| `tenant_models` | A tenant's own models, each pointing at a vault key; at most one `selected` |

`model_name` is the provider's name for a model and never a foreign key.
[Models](models.md#routing-from-saved-settings) owns provider routing.

### billing

| Table | Purpose | Notes |
|---|---|---|
| `wallets` | The tenant's balance and reserved headroom (`balance_nanos`, `reserved_nanos`) | `balance_nanos` goes negative while the tenant owes; available balance is `balance_nanos - reserved_nanos` |
| `usage_events` | Immutable usage records for model calls, decisions and run time | `UNIQUE (run_id, kind, seq)` prevents duplicate charges. `attempt_opened` marks the start of an attempt. |
| `usage_settlement_queue` | Unsettled event pointers (`event_id` FK to `usage_events`) | Claimed with `FOR UPDATE SKIP LOCKED` and deleted by `billing.settle_usage_events` |
| `credit_tranches` | Per-replica leased spending tranches (30 s TTL) | Reserved against `wallets.reserved_nanos`; reclaimed on expiry or depletion |
| `credit_holds` | Per-attempt low-balance holds (< $10 accounts) | Reserved against `wallets.reserved_nanos`; released after attempt events settle |
| `usage_daily` | Usage and run counts per tenant, day, fleet and model | Upserted in batches by `billing.settle_usage_events`; rebuildable from `usage_events` |

Usage events and daily totals survive account deletion.
Deleting the account removes its wallet, credit tranches and holds.
See [billing](billing.md) for how the daemon records and settles charges.

### vault and memory

| Table | Purpose |
|---|---|
| `vault.secrets` | One encrypted secret per workspace and key name |
| `memory.entries` | A fleet's durable memory, reached only through the `memory_runtime` role |

### Deletion matrix

- **User.** Goes: memberships, command-line credentials. Stays: API keys they made, usage events.
- **Fleet purge.** Goes: lanes, inbox, messages, items, gates, deliveries, schedules, triggers, grants, channels, memory, active attempts, task rows and checkpoints.
  Stays: usage events, settled attempts, retry receipts, decision and effect receipts, and repository bases.
  Unreferenced objects enter storage collection; remote purges stay tracked.
- **Workspace.** Goes: its fleets as above, installs, secrets, private bases, pages and checkpoint objects.
  Stays: usage events, task and effect receipts, retry receipts, checkpoint purges.
- **Tenant (account erasure).** Goes: workspaces as above, users, wallet, credit tranches, credit holds, tenant models, invites, API keys, and runners with their connections and history.
  Stays: usage events and daily rows; attempts, naming no runner.
- **Runner retired after revoke.** Goes: its connections, parks and history. Stays: usage events and settled attempts, with `runner_id` set NULL.
- **Device session or OAuth nonce.** An expired session stays and every read refuses it; a nonce is deleted when spent.

## Limits

- `identity.cli_credentials.tenant_id` restates `identity.users.tenant_id` with no consistency rule in its file.
- `fleet.approval_gates.turn_id` and `thread.deliveries.turn_id` hold a turn id with no foreign key.
- No retention policy exists; nothing deletes settled runs or runner history.

## Related

- [Thread model](thread_model.md): the conversation tables column by column.
- [Billing](billing.md): the money tables' write path.
- [Checkpoints](checkpoints.md): the checkpoint system.
- [SQL standard](../../.orly/standards/domains/sql.md): every schema rule.
