---
type: reference
audience: contributor
verified: 2026-12-24
executable: false
---

# Postgres schemas

> A fleet has disappeared, but its charges still show up in a report. Did the purge fail?
> Check the [deletion matrix](#deletion-matrix) or return to the [architecture index](./README.md).

## What it is

This page says which Postgres schema each table lives in, what each table is for, and how tables link and delete.
Each table's columns live only in its file under `rustd/crates/daemon/afd_db/schema/`. The interactive live-introspected Entity-Relationship diagram and audit report live at [`data_model.html`](./data_model.html) (62 tables across 9 schemas).

## Why it exists

A transcript belongs to a fleet, while its charges must survive a purge.
Before adding a table, decide who owns its rows and when to delete them.
Check the [layout](#layout) first to see whether another table already stores the same information.

## How it behaves

### Rules

Follow the [SQL standard](../../.orly/standards/domains/sql.md) for placement (SQL-PLACE), foreign keys (SQL-FKNAME), retry keys (SQL-RETRYKEY) and deletion (SQL-ERASE).
Define application values such as status names once in Rust and pass them to SQL as parameters.

When Postgres rejects a foreign key, match both the SQLSTATE (`23503` or `23001`) and the constraint name (SQL-FKSTATE).
Use the table name without its schema for `<table>` below.

| Object | Name | Example |
|---|---|---|
| Foreign key | `fk_<table>_<column>` | `fk_active_turns_thread_id` |
| Composite foreign key | `fk_<table>_<first column>_scope` | `fk_task_items_task_id_scope` |
| Unique | `uq_<table>_<columns>` | `uq_active_turns_thread_id_producer_producer_key` |
| Index | `idx_<table>_<columns>` | `idx_done_turns_fleet_id_created_at_id` |
| Partial index | `idx_<table>_<columns>_<state>` | `idx_threads_ready_schedule` |
| Check | `ck_<table>_<rule>` | `ck_runners_owner` |
| Trigger | `trg_<table>_<what>` | `trg_history_refuse_update` |

When a parent row disappears, Postgres must find its children to apply `ON DELETE CASCADE`.
The parent's unique key already has an index, but Postgres creates no matching index on the child.
Index the child's foreign key unless an existing index or unique key starts with those columns.

### Files and migrations

Give each new table its own timestamped file with the full `CREATE TABLE` statement, constraints, indexes and grants.
Register it in `afd_db/src/migration.rs` after the tables it references.
See the [project instructions](../../.orly/LOCAL.md) for the exception when two tables need each other.

Four foreign keys close a cycle, each in the later table's file.
They run from `loops.threads` to `loops.runs`, `fleet.tasks` to `runner.checkpoints`, `fleet.task_items` to `fleet.tasks`, and `model.platform_models` to `model.decision_revisions`.

- `loops.threads.active_run_id` points to `loops.runs`.
- `fleet.tasks.checkpoint_id` points to `runner.checkpoints`.
- `fleet.task_items.durable_task_id` points to `fleet.tasks` within the same fleet and workspace.
- `model.platform_models.decision_revision_id` points to `model.decision_revisions`.

The migration runner waits a limited time for an advisory lock before it runs SQLx's `Migrator`.
SQLx records checksums in `audit._sqlx_migrations` and rejects changes to files it already applied.

### Runtime SQL

Put each static statement in a `.sql` file beside the Rust function that runs it.
Load it with `include_str!` and document its parameters, permissions and locks.
The code that accesses a table uses the caller's connection or transaction directly.

If you rename a column, the `afd_fleet` integration test `test_integration_statements` can find queries that still use its old name.
It runs `PREPARE` on runtime SQL against a rebuilt schema.

### Layout

| Schema | Owns |
|---|---|
| `identity` | Accounts, people, workspaces, memberships, invites, and self-hosted Rauthy user API keys (`api_keys`; hosted keys live in Clerk) |
| `fleet` | Fleets, their triggers, schedules, file uploads (`uploads`), approval cards (`approvals`) and durable tasks (`tasks`, `task_items`, `task_inputs`, `task_commits`) |
| `loops` | Execution threads (`threads`), hot turn queue (`active_turns`), append-only transcript (`done_turns`), run records (`runs`), tool items (`items`), outbound app replies (`done_app_turns`), compactions (`compactions`), retry receipts (`replay_receipts`), timers (`timers`), web call receipts (`run_web_calls`), and subagent roles (`subagent_roles`) |
| `runner` | Enrolled hosts, host-connection heartbeats (`connections`), warm sandbox parks (`parks`), history, decision calls, and checkpoints |
| `app` | The app catalogue, organization connections, channel bindings, person links, OAuth nonces, and organization Model Context Protocol (MCP) servers |
| `model` | Model catalogue, prices, platform defaults, tenant models |
| `billing` | The wallet and every charge against it |
| `vault` | Encrypted secrets |
| `memory` | Fleet memory, behind its own database role |

### identity

```
 tenants ◀── workspaces
    ▲  ◀── users ◀── api_keys (self-hosted Rauthy)
    ▲  ◀── memberships ──▶ users
    ▲  ◀── invites ──▶ users (invited_by / accepted_by)
```

| Table | Purpose | Notes |
|---|---|---|
| `tenants` | Billing and ownership root | Immutable; `identity.lock_tenant` locks it for model selection writes |
| `workspaces` | Isolation unit inside a tenant | Immutable; `UNIQUE (id, tenant_id)` for composite references; `identity.lock_thread_storage` (shared workspace + exclusive lane/repo) and `identity.lock_workspace_storage` (exclusive key rotation and Garbage Collection (GC)) |
| `users` | One person, bound to a sign-in subject | Immutable; `identity.lock_user` holds a person against deletion; `oidc_subject` resolves API keys and CLI OIDC tokens |
| `api_keys` | Self-hosted Rauthy user `ak_` API keys (`token_hash` SHA-256) | Empty on hosted Clerk deployments; `ON DELETE CASCADE` from `identity.users`; unique active name where `revoked_at IS NULL` |
| `memberships` | Person to tenant, with a role | Immutable; a role change is a delete and an insert |
| `invites` | An emailed offer to join a tenant | `resolved_at` is NULL while pending |

### fleet

```
 identity.workspaces ◀── fleets
 fleet.fleets ◀── triggers, schedules, uploads, access_restrictions, repositories,
                  approvals, activity_counters (1:1), loops.threads,
                  tasks (1:1 with loops.threads via fk_tasks_thread) ◀── task_items, task_inputs, task_commits
```

| Table | Purpose | Notes |
|---|---|---|
| `fleets` | The agent a workspace talks to: name, `tenant_model_id`, `http_egress`, `package_domains` | `UNIQUE (workspace_id, name)`; `status` is `active` or `archived`; no instructions column |
| `triggers` | One webhook source, GitHub App subscription or Slack channel that wakes a fleet | `trigger_type` and `source` select the row; `UNIQUE (fleet_id, trigger_type, source)` |
| `schedules` | Cron or one-shot runs, driven by `loops.timers` | `source` is `api` for a person's schedule, `fleet` for one added by `schedule` |
| `uploads` | Uploaded conversation files pointing to `[checkpoint.storage]` objects | Composite `(fleet_id, workspace_id)` foreign key (`ON DELETE CASCADE`); delete trigger queues `runner.checkpoint_purges` |
| `access_restrictions` | Optional per-fleet opt-out from a workspace app, host-bound secret (`vault`), or MCP server (`mcp`) | Insert-and-delete only (`refuse-update` trigger); `UNIQUE (fleet_id, resource_namespace, resource_name)` |
| `repositories` | Optional provider-agnostic checkout repositories attached to a fleet (`github`, `gitlab`) | Plain config (no permissions or cards); `UNIQUE (fleet_id, provider, lower(repository))` |
| `approvals` | A card waiting for a person (`question` or `access_restore`, with `resource_namespace`/`resource_name` and `resolution` JSONB) | Append-only once resolved; partial unique index on open `(fleet_id, resource_namespace, resource_name)`; no `DELETE` grant |
| `activity_counters` | Dashboard totals for event counts and budget spend | `loops.active_turns` triggers count opened turns; `billing.usage_events_settle()` updates `budget_used_nanos` synchronously |
| `tasks` | One durable objective, its limits, lifecycle, `reply` JSONB and `wait_state` JSONB | Attached 1:1 to a `loops.threads` row (`id = thread_id`, `fk_tasks_thread`, `thread_type = 'task'`); `checkpoint_id` points at its recovery generation |
| `task_items` | Immutable interpretation receipts, each with one reply receipt | Survive turn cleanup |
| `task_inputs` | Accepted task input and its consumption order, with one apply receipt | Immutable; unique per task and item, and per task and sequence |
| `task_commits` | A publication's authority, acknowledgement, confirmed commit and private target | Only the acknowledgement and target may change; a purge clears the target |

`triggers` is a table, because a run adds and removes one row at a time and ingress finds rows by workspace, trigger type and source.
A durable task's accepted plan is its source turn's `plan` column (`loops.active_turns` / `loops.done_turns`), and its retry keys live in `loops.replay_receipts`.

### loops

```
 fleet.fleets ◀── loops.threads (chat 1:1 id = fleet_id; task 1:1 with fleet.tasks; subagent via parent_thread_id)
 loops.threads ◀── loops.active_turns (hot queue, pruned on settle), loops.done_turns (append-only transcript),
                loops.subagent_roles, runner.parks (1:1 sticky sandbox), loops.compactions (1:1)
 loops.threads.head_checkpoint_id ──▶ runner.checkpoints;  loops.threads.active_connection_id ──▶ runner.connections
 loops.runs ──▶ runner.runners, runner.connections;  loops.runs ··▶ fleets, threads, turns: no foreign key
 loops.items ──▶ fleet.fleets;  loops.done_app_turns ──▶ fleet.fleets;  loops.timers ──▶ fleet.schedules (optional)
 loops.replay_receipts: no foreign keys
```

[Thread model](thread_model.md) owns every column and key of the `loops` tables; `loops.done_turns` and `loops.replay_receipts` are append-only.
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
| `decision_calls` | A decision call's identity, `snapshot` JSONB and `receipt` JSONB | Survives deletion of its attempt and turn |
| `decision_payloads` | Private evidence and answers for a call | Fleet deletion removes them; accounting stays |
| `checkpoints` | A lane's capture plan (`runtime_env`, `manifest`, `task_state` JSONB) and recoverable generation | Bound directly via `thread_id NOT NULL` to `loops.threads` (`chat`, `task`, or `subagent`) |
| `checkpoint_pages` | Immutable manifest pages | Owned by a checkpoint or a base |
| `checkpoint_bases` | A verified repository base kept on its own | Outlives its first task |
| `checkpoint_objects` | Encryption details for each stored object, including the cipher and nonce | Keys stay outside this table. Deleting a row queues the remote object for removal. |
| `checkpoint_object_refs` | Links from checkpoints and repository bases to stored objects | These links never change. Garbage collection skips any object with a link. |
| `checkpoint_pins` | A temporary hold that protects a checkpoint during capture or restore | `ck_checkpoint_pins_shape` |
| `checkpoint_purges` | Remote objects awaiting deletion | No foreign key to the former owner |

`idx_runs_runner_id_unbilled` lets a runner's retirement refuse a host that still owes an unbilled runtime tail (`delete_runner_if_in_state.sql`).
Run counts per runner are the metric `agentsfleet_runner_runs_total`; no table holds them.

### app

| Table | Purpose |
|---|---|
| `catalog` | One row per app people can connect, published by the [apps playbook](../../playbooks/operations/apps/001_playbook.md); the API role can only read it. See [the registry](apps.md#the-registry). |
| `connections` | An outside account (Slack team, GitHub installation, Jira site, Linear or Zoho org) bound to a tenant (`tenant_id`), plus public display and routing `metadata` JSONB; credentials stay in `vault.tenant_secrets` |
| `person_links` | An OAuth-proved Slack person bound to a tenant member (`connection_id` referencing `app.connections(id)`); cascades with the connection |
| `channels` | The Slack channel that owns a fleet's notices |
| `oauth_nonces` | A connect's single-use 256-bit state nonce, stored as a SHA-256 digest; spent by `DELETE … RETURNING` |
| `mcp_servers` | Organization Model Context Protocol (MCP) server definitions (`tenant_id`) with `probe_status` JSONB |

### model

| Table | Purpose |
|---|---|
| `platform_models` | Curated model identities, context limits and the current decision selection |
| `platform_model_prices` | Prices per prompt-size tier and date range, in integer nanos per million tokens |
| `decision_revisions` | Immutable reviewed decision definitions |
| `revision` | Singleton counter, bumped by every catalogue edit |
| `platform_defaults` | Default model per provider, and the admin workspace holding its key |
| `tenant_models` | A tenant's models and their vault keys. Only one model can be `selected`. |

Use the model's `id` for foreign keys.
`model_name` is the name the provider accepts in API calls.
See [models](models.md#routing-from-saved-settings) for how the daemon chooses a provider.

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
| `vault.secrets` | One encrypted secret per workspace and key name, with explicit `meta_kind` and required `meta_host` (`custom_secret`) |
| `vault.tenant_secrets` | One encrypted organization secret per tenant and key name (app connection handles and inline write-only MCP tokens) |
| `memory.entries` | Facts a fleet remembers across turns |
| `memory.ingest_jobs` | Settled turns awaiting fact extraction, with one job per fleet and turn |

Only `memory_runtime` can access the memory tables at runtime.
The API switches to that role inside the transaction.

### Deletion matrix

- **User.** Goes: memberships and self-hosted `identity.api_keys` (cascade-deleted with `identity.users`). Hosted Clerk revokes OIDC refresh tokens and `ak_` keys at the provider. Stays: usage events.
- **Fleet purge.** Removes lanes, turns, items, approvals, deliveries, schedules, triggers, uploads, access restrictions, repositories, channels, memory, active runs, tasks, and checkpoints.
  It also queues bucket removal in `runner.checkpoint_purges`.
  Keeps usage events, settled runs, retry receipts, decision and commit receipts, and repository bases.
- **Workspace.** Goes: its fleets as above, workspace secrets, private bases, pages and checkpoint objects.
  Stays: usage events, task and commit receipts, retry receipts, checkpoint purges.
- **Tenant (account erasure).** Goes: workspaces as above, organization app connections (`app.connections`, cascading `app.person_links`), organization MCP servers (`app.mcp_servers`), organization vault entries (`vault.tenant_secrets`), users, wallet, tenant models, invites, and runners with their connections and history.
  Stays: usage events and daily rows; runs, naming no runner.
- **Runner retired after revoke.** Goes: its connections, parks and history. Stays: usage events and settled runs, with `runner_id` set NULL.
- **OAuth nonce.** Deleted when spent; expired nonces are refused on read.

## Limits

- `fleet.approvals.turn_id` and `loops.done_app_turns.turn_id` hold a turn id with no foreign key.
- No retention policy exists; nothing deletes settled runs or runner history.

## Related

- [Interactive Data Model (`data_model.html`)](./data_model.html): live-introspected ER diagram, Rust `FromRow` mappings, and governance audit.
- [Thread model](thread_model.md): the conversation tables column by column.
- [Billing](billing.md): the money tables' write path.
- [Checkpoints](checkpoints.md): the checkpoint system.
- [SQL standard](../../.orly/standards/domains/sql.md): every schema rule.
