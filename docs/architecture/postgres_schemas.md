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
Each table's columns live only in its file under `rustd/crates/daemon/afd_db/schema/`, and the interactive live-introspected Entity-Relationship diagram and audit report live at [`data_model.html`](./data_model.html) (57 tables across 9 schemas).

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
| Foreign key | `fk_<table>_<column>` | `fk_inbox_thread_id` |
| Composite foreign key | `fk_<table>_<first column>_scope` | `fk_task_items_task_id_scope` |
| Unique | `uq_<table>_<columns>` | `uq_inbox_thread_id_producer_producer_key` |
| Index | `idx_<table>_<columns>` | `idx_messages_fleet_id_created_at_id` |
| Partial index | `idx_<table>_<columns>_<state>` | `idx_threads_ready_schedule` |
| Check | `ck_<table>_<rule>` | `ck_runners_owner` |
| Trigger | `trg_<table>_<what>` | `trg_history_refuse_update` |

Every foreign-key column gets an index unless it leads another index or unique key.
Postgres indexes neither side of a foreign key on its own, and every `ON DELETE CASCADE` scans the child.

### Files and migrations

One file per table, its whole `CREATE`, and the single `ALTER` exception are in [the project instructions](../../.orly/LOCAL.md) and the SQL standard.
Files apply in foreign-key order from the list in `afd_db/src/migration.rs`.

Four foreign keys close a cycle, each in the later table's file.
They run from `loops.threads` to `runner.checkpoints`, `fleet.tasks` to `runner.checkpoints`, `fleet.task_items` to `fleet.tasks`, and `model.platform_models` to `model.decision_revisions`.

SQLx's `Migrator` applies the files under a bounded advisory lock and keeps checksums in the `audit` schema, so an edited applied file is refused.

### Runtime SQL

Every static statement is a `.sql` file beside the use case that runs it.
A typed Rust function loads it with `include_str!` and states its parameters, authorization and locks.

One integration test `PREPARE`s every `.sql` file against the rebuilt schema, so a stale column fails before merge.
A domain store takes the caller's connection or transaction; there is no generic repository trait.

### Layout

| Schema | Owns |
|---|---|
| `identity` | Accounts, people, workspaces, memberships, invites (API keys and CLI sessions live in Clerk) |
| `fleet` | Fleets, their triggers, schedules, approval cards (`approvals`) and durable tasks (`tasks`, `task_items`, `task_inputs`, `task_commits`) |
| `loops` | Execution threads (`threads`), hot turn queue (`inbox`), append-only transcript (`messages`), run records (`runs`), tool items (`items`), outbound deliveries (`deliveries`), compactions (`compactions`), retry receipts (`replay_receipts`), timers (`timers`), web call receipts (`run_web_calls`), and subagent roles (`subagent_roles`) |
| `runner` | Enrolled hosts, host-connection heartbeats (`connections`), warm sandbox parks (`parks`), history, decision calls, and checkpoints |
| `connector` | Outside accounts, channel bindings, fleet-to-service grants |
| `model` | Model catalogue, prices, platform defaults, tenant models |
| `billing` | The wallet and every charge against it |
| `vault` | Encrypted secrets |
| `memory` | Fleet memory, behind its own database role |

### identity

```
 tenants ◀── workspaces
    ▲  ◀── users
    ▲  ◀── memberships ──▶ users
    ▲  ◀── invites ──▶ users (invited_by / accepted_by)
```

| Table | Purpose | Notes |
|---|---|---|
| `tenants` | Billing and ownership root | Immutable; `identity.lock_tenant` locks it for model selection writes |
| `workspaces` | Isolation unit inside a tenant | Immutable; `UNIQUE (id, tenant_id)` for composite references; `identity.lock_thread_storage` (shared workspace + exclusive lane/repo) and `identity.lock_workspace_storage` (exclusive key rotation and Garbage Collection (GC)) |
| `users` | One person, bound to a sign-in subject | Immutable; `identity.lock_user` holds a person against deletion; `oidc_subject` resolves Clerk API keys and CLI OIDC tokens |
| `memberships` | Person to tenant, with a role | Immutable; a role change is a delete and an insert |
| `invites` | An emailed offer to join a tenant | `resolved_at` is NULL while pending |

### fleet

```
 identity.workspaces ◀── fleets
 fleet.fleets ◀── triggers, schedules, activity_counters (1:1), loops.threads,
                  approvals ──▶ connector.integration_grants,
                  tasks (1:1 with loops.threads via fk_tasks_thread) ◀── task_items, task_inputs, task_commits
```

| Table | Purpose | Notes |
|---|---|---|
| `fleets` | The agent a workspace talks to: name, `model_ref`, `http_egress`, `package_domains` | `UNIQUE (workspace_id, name)`; `status` is `active` or `archived`; no instructions column |
| `triggers` | One webhook source, GitHub App subscription or Slack channel that wakes a fleet | `trigger_type` and `source` select the row; `UNIQUE (fleet_id, trigger_type, source)` |
| `schedules` | Cron or one-shot runs, driven by `loops.timers` | `source` is `api` for a person's schedule, `fleet` for one added by `cron_add` |
| `approvals` | A card waiting for a person (`kind`, `summary`, `impact`, `resolution` JSONB) | No `DELETE` grant; goes only with its fleet |
| `activity_counters` | Dashboard totals for event counts and budget spend | `loops.inbox` triggers count opened turns; `billing.usage_events_settle()` updates `budget_used_nanos` synchronously |
| `tasks` | One durable objective, its limits, lifecycle, `reply` JSONB and `wait_state` JSONB | Attached 1:1 to a `loops.threads` row (`id = thread_id`, `fk_tasks_thread`, `thread_type = 'task'`); `checkpoint_id` points at its recovery generation |
| `task_items` | Immutable interpretation receipts, each with one reply receipt | Survive turn cleanup |
| `task_inputs` | Accepted task input and its consumption order, with one apply receipt | Immutable; unique per task and item, and per task and sequence |
| `task_commits` | A publication's authority, acknowledgement, confirmed commit and private target | Only the acknowledgement and target may change; a purge clears the target |

`triggers` is a table, because a run adds and removes one row at a time and ingress finds rows by workspace, trigger type and source.
A durable task's accepted plan is its source turn's `plan` column (`loops.inbox` / `loops.messages`), and its retry keys live in `loops.replay_receipts`.

### loops

```
 fleet.fleets ◀── loops.threads (chat 1:1 id = fleet_id; task 1:1 with fleet.tasks; subagent via parent_thread_id)
 loops.threads ◀── loops.inbox (hot queue, pruned on settle), loops.messages (append-only transcript),
                loops.subagent_roles, runner.parks (1:1 sticky sandbox), loops.compactions (1:1)
 loops.threads.head_checkpoint_id ──▶ runner.checkpoints;  loops.threads.active_connection_id ──▶ runner.connections
 loops.runs ──▶ runner.runners, runner.connections;  loops.runs ··▶ fleets, threads, turns: no foreign key
 loops.items ──▶ fleet.fleets;  loops.deliveries ──▶ fleet.fleets;  loops.timers ──▶ fleet.schedules (optional)
 loops.replay_receipts: no foreign keys
```

[Thread model](thread_model.md) owns every column and key of the `loops` tables; `loops.messages` and `loops.replay_receipts` are append-only.
After a fleet create's retry window ([API resources](./api_resources.md#shared-wire-rules)), the next claim deletes the expired receipt and files its own (`afd_fleet_lifecycle`'s `replay/sql/expire.sql`).

### runner

```
 runners ◀── connections (host heartbeat, fillfactor = 50), parks (lane affinity, fillfactor = 70), history
 runners ◀── loops.runs;  connections ◀── loops.runs (active_connection_id)
 runners ──▶ identity.tenants (NULL for a platform runner)
 checkpoints ──▶ loops.threads (thread_id NOT NULL);  checkpoints ──▶ checkpoint_bases
 checkpoints, checkpoint_bases ◀── checkpoint_pages, checkpoint_object_refs ──▶ checkpoint_objects
 checkpoints ◀── checkpoint_pins
 checkpoint_purges: no foreign key, written by the object delete trigger
```

| Table | Purpose | Notes |
|---|---|---|
| `runners` | An enrolled host: policy, health, `cordon`, `selftest`, and `host_specs` JSONB, and owner | `ck_runners_owner`: `tenant_id` is set exactly when `platform_owned` is false; `uq_runners_tenant_id_host_id` registers a host once per owner |
| `connections` | Active host-connection heartbeat (`heartbeat_expires_at`, `closed_at`) | `fillfactor = 50`; one row renewed every 15 s covers all attempts on that host |
| `parks` | Sticky warm sandbox affinity per lane (`thread_id`, `runner_id`, `expires_at`) | `fillfactor = 70`; keeps runner affinity off `loops.threads` |
| `history` | Append-only runner events | One row per offline episode, keyed by the heartbeat it observed |
| `decision_calls` | A decision call's identity, `snapshot` JSONB, reservation, and `receipt` JSONB | Survives deletion of its attempt and turn |
| `decision_payloads` | Private evidence and answers for a call | Fleet deletion removes them; accounting stays |
| `checkpoints` | A lane's capture plan (`runtime_env`, `manifest`, `task_state` JSONB) and recoverable generation | Bound directly via `thread_id NOT NULL` to `loops.threads` (`chat`, `task`, or `subagent`) |
| `checkpoint_pages` | Immutable manifest pages | Owned by a checkpoint or a base |
| `checkpoint_bases` | A verified repository base kept on its own | Outlives its first task |
| `checkpoint_objects` | Sealed object custody for every checkpoint; each row records its cipher and nonce, never a key | Erasure records a purge |
| `checkpoint_object_refs` | Checkpoint-to-object and base-to-object edges | Immutable; a referenced object is never collected |
| `checkpoint_pins` | A capture's or restore's hold on one checkpoint | `ck_checkpoint_pins_shape` |
| `checkpoint_purges` | Remote-delete custody for a removed object | No owner foreign key |

`idx_runs_runner_id_unbilled` lets a runner's retirement refuse a host that still owes an unbilled runtime tail (`delete_runner_if_in_state.sql`).
Run counts per runner are the metric `agentsfleet_runner_runs_total`; no table holds them.

### connector

| Table | Purpose |
|---|---|
| `installs` | An outside account (Slack team, GitHub installation) bound to a workspace; credentials stay in the vault |
| `person_links` | An OAuth-proved Slack person bound to a workspace member; cascades with the install |
| `channels` | The Slack channel that owns a fleet's notices |
| `integration_grants` | A fleet's request for one secret or integration and a person's answer; `UNIQUE (fleet_id, service)` |
| `oauth_nonces` | A connect's single-use 256-bit state nonce, stored as a SHA-256 digest; spent by `DELETE … RETURNING` |
| `mcp_servers` | Workspace Model Context Protocol (MCP) server definitions with `probe_status` JSONB |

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
| `wallets` | The tenant's balance (`balance_nanos`, `exhausted_at`) | `balance_nanos` goes negative while the tenant owes; leaf lock in `tenant_id` order |
| `usage_events` | Strictly append-only priced request or runtime event | Immutable (no `UPDATE`/`DELETE`); `UNIQUE (run_id, kind, seq)` |
| `usage_daily` | Usage and run counts per tenant, day, fleet and model | Upserted synchronously by `billing.usage_events_settle()`; rebuildable from `usage_events` |

Money outlives every deletion.
These tables hold tenant, workspace, fleet and attempt ids with no foreign key.
[Billing](billing.md) owns the direct atomic settlement write path.

### vault and memory

| Table | Purpose |
|---|---|
| `vault.secrets` | One encrypted secret per workspace and key name |
| `memory.entries` | A fleet's durable memory, reached only through the `memory_runtime` role |

### Deletion matrix

- **User.** Goes: memberships; Clerk revokes their OIDC refresh tokens and user-scoped `ak_` API keys at the identity provider. Stays: usage events.
- **Fleet purge.** Goes: lanes, inbox, messages, items, approvals, deliveries, schedules, triggers, grants, channels, memory, active runs, task rows and checkpoints.
  Stays: usage events, settled runs, retry receipts, decision and commit receipts, and repository bases.
  Unreferenced objects enter storage collection; remote purges stay tracked.
- **Workspace.** Goes: its fleets as above, installs, secrets, private bases, pages and checkpoint objects.
  Stays: usage events, task and commit receipts, retry receipts, checkpoint purges.
- **Tenant (account erasure).** Goes: workspaces as above, users, wallet, tenant models, invites, and runners with their connections and history.
  Stays: usage events and daily rows; runs, naming no runner.
- **Runner retired after revoke.** Goes: its connections, parks and history. Stays: usage events and settled runs, with `runner_id` set NULL.
- **OAuth nonce.** Deleted when spent; expired nonces are refused on read.

## Limits

- `fleet.approvals.turn_id` and `loops.deliveries.turn_id` hold a turn id with no foreign key.
- No retention policy exists; nothing deletes settled runs or runner history.

## Related

- [Interactive Data Model (`data_model.html`)](./data_model.html): live-introspected ER diagram, Rust `FromRow` mappings, and governance audit.
- [Thread model](thread_model.md): the conversation tables column by column.
- [Billing](billing.md): the money tables' write path.
- [Checkpoints](checkpoints.md): the checkpoint system.
- [SQL standard](../../.orly/standards/domains/sql.md): every schema rule.
