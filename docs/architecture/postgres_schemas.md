---
type: reference
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Postgres schemas

> A fleet has disappeared, but its charges still show up in a report. Did the purge fail?
> Check the [deletion matrix](#deletion-matrix) or return to the [architecture index](./README.md).

## What it is

The tables below show where Postgres stores each record and which other records it depends on.
For column definitions, start with the table's file under `rustd/crates/daemon/afd_db/schema/`.
Check later migrations for changes.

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
| Foreign key | `fk_<table>_<column>` | `fk_workspaces_tenant_id` |
| Composite foreign key | `fk_<table>_<first column>_scope` | `fk_inbox_durable_task_id_scope` |
| Unique | `uq_<table>_<columns>` | `uq_inbox_lane_id_producer_producer_key` |
| Index | `idx_<table>_<columns>` | `idx_messages_fleet_id_created_at_id` |
| Partial index | `idx_<table>_<columns>_<state>` | `idx_lanes_ready_schedule` |
| Check | `ck_<table>_<rule>` | `ck_runners_owner` |
| Trigger | `trg_<table>_<what>` | `trg_history_refuse_update` |

When a parent row disappears, Postgres must find its children to apply `ON DELETE CASCADE`.
The parent's unique key already has an index, but Postgres creates no matching index on the child.
Index the child's foreign key unless an existing index or unique key starts with those columns.

### Files and migrations

Give each new table its own timestamped file with the full `CREATE TABLE` statement, constraints, indexes and grants.
Register it in `afd_db/src/migration.rs` after the tables it references.
See the [project instructions](../../.orly/LOCAL.md) for the exception when two tables need each other.

For a cycle, add the missing foreign key with `ALTER TABLE` in the later table's file.
Four references use this pattern.

- `exec.lanes.active_attempt_id` points to `exec.attempts`.
- `fleet.durable_tasks.checkpoint_id` points to `runner.checkpoints`.
- `fleet.durable_task_items.durable_task_id` points to `fleet.durable_tasks` within the same fleet and workspace.
- `model.platform_models.decision_revision_id` points to `model.decision_revisions`.

The migration runner waits a limited time for an advisory lock before it runs SQLx's `Migrator`.
SQLx records checksums in `audit._sqlx_migrations` and rejects changes to files it already applied.

### Runtime SQL

Put each static statement in a `.sql` file beside the Rust function that runs it.
Load it with `include_str!` and document its parameters, permissions and locks.
The code that accesses a table uses the caller's connection or transaction directly.

If you rename a column, the `afd_fleet` integration test `integration_statements` can find queries that still use its old name.
It runs `PREPARE` on runtime SQL against a rebuilt schema.

### Layout

| Schema | Owns |
|---|---|
| `identity` | Accounts, people, membership, credentials |
| `fleet` | Fleets, their triggers, schedules, approval cards and durable tasks |
| `exec` | Execution lanes, queued turns (`inbox`), completed turns (`messages`), run attempts and reusable subagent roles |
| `thread` | Tool calls, outgoing replies, compacted conversations, retry receipts, timers and web request records |
| `runner` | Enrolled hosts, connection leases, warm sandboxes, runner history, decision calls and checkpoints |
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
| `tenants` | Account that owns workspaces and pays for usage | Immutable. `identity.lock_tenant` locks the account when model selection changes. |
| `workspaces` | Separate resources within a tenant | Immutable. `UNIQUE (id, tenant_id)` supports composite foreign keys. See the storage locks below. |
| `users` | A person and their sign-in identity | Immutable. `identity.lock_user` prevents deletion during a request. |
| `memberships` | A person's role in a tenant | To change roles, delete the membership and insert its replacement. |
| `invites` | An emailed offer to join a tenant | `resolved_at` is NULL while pending |
| `api_keys` | Digest and display suffix for each tenant automation token | Keys outlive the admin who created them. |
| `cli_credentials` | One command-line login per machine | Stores only the token hash. |
| `device_sessions` | A command-line login in progress | A session can start before the user exists, so it has no foreign key to `users`. |

`identity.lock_lane_storage` takes a shared lock on the workspace and an exclusive lock on the lane or repository.
Key rotation and garbage collection use `identity.lock_workspace_storage` to lock the whole workspace exclusively.

### fleet

```
 identity.workspaces ◀── fleets
 fleet.fleets ◀── triggers, schedules, activity_counters (1:1), exec.lanes,
                  approval_gates ──▶ connector.integration_grants,
                  durable_tasks (1:1 with exec.lanes via fk_durable_tasks_lane) ◀── durable_task_items, durable_task_inputs, durable_task_effects
```

| Table | Purpose | Notes |
|---|---|---|
| `fleets` | Agent name, `tenant_model_id`, `http_egress` and `package_domains` | `UNIQUE (workspace_id, name)`. A NULL `tenant_model_id` selects the platform default. The fleet can be `active` or `archived`. |
| `triggers` | Webhook source, GitHub App subscription or Slack channel that wakes a fleet | `UNIQUE (fleet_id, trigger_type, source)` |
| `schedules` | Recurring or one-time schedules and their time zones | `source` is `api` for a person's schedule and `fleet` for a fleet-owned schedule. The `schedule` tool creates timers directly. |
| `approval_gates` | A run's question or a fleet's access request awaiting a person's answer | Only fleet deletion removes the card. The runtime has no `DELETE` grant. |
| `activity_counters` | Dashboard totals for events and spending | `exec.inbox` triggers count opened turns. `billing.settle_usage_events` batches changes to `budget_used_nanos` and counts outstanding `attempt_opened` events. |
| `durable_tasks` | Task objective, usage, status and any checks the task awaits on a specific commit | `fk_durable_tasks_lane` ties the task to one `exec.lanes` row with the same ID and `lane_type = 'task'`. `checkpoint_id` identifies its recovery point. |
| `durable_task_items` | Record of how a tool call applies to a task | Each item can record one reply. It outlives the turn that created it. |
| `durable_task_inputs` | Accepted input, its meaning and the order in which the task consumes it | Each input uses its item's ID and a unique sequence number within the task. A run records once that it applied the input. |
| `durable_task_effects` | Permission to publish a change, its outcome, confirmed commit and private target | The request stays fixed. A purge clears the private target and keeps the publication record. |

To investigate a missed build, match `fleet.schedules.id` to `thread.timers.schedule_id`.
Check the active timer's next firing time (`fire_at`) and how often it has fired (`fired_count`).
See [timers and scheduled wakes](./datastore_scaling.md#timers-and-scheduled-wakes) for how the daemon runs the schedule.

If a webhook missed the fleet, check the workspace, trigger type and source together.
A fleet can have several triggers.
Changing one means removing its row and adding a replacement.

To trace a task back to the request that started it, follow `originating_durable_task_item_id` to `fleet.durable_task_items`.
The item's `turn_id` identifies the original turn.
Look for it in `exec.inbox` while it runs and in `exec.messages` after it settles.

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

The [thread model](thread_model.md) describes how a turn moves from `exec.inbox` into the append-only transcript in `exec.messages`.
The diagram also shows links that Postgres leaves to the application, including `exec.lanes.head_checkpoint_id`.

`define_subagent` saves a role in `exec.subagent_roles` for the conversation's root lane.
Each `invoke_subagent` call looks up that role by `(root_lane_id, name)`.
The role survives individual subagent runs.

`thread.replay_receipts` rejects updates, so a retry can recover the original result.
After the [fleet creation retry window](./api_resources.md#shared-wire-rules), the next request with the same key replaces the expired receipt.
See `replay/sql/expire.sql` in `afd_fleet_lifecycle`.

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
| `runners` | An enrolled host, its owner, policy, health, self-test and latest heartbeat data | `ck_runners_owner` requires a tenant ID exactly when `platform_owned` is false. `uq_runners_tenant_id_host_id` registers a host once per owner. |
| `connections` | Current connection lease (`lease_expires_at`, `worker_credits`, `closed_at`) | By default, one heartbeat renews the lease for all attempts on the host every 15 seconds. `fillfactor = 50`. |
| `parks` | Where to reuse a warm sandbox for a lane (`lane_id`, `runner_id`, `expires_at`) | `fillfactor = 70`. These rows change independently of `exec.lanes`. |
| `history` | Append-only runner events | The last heartbeat identifies an offline period, so repeated checks record it only once. |
| `decision_calls` | A decision call's identity, frozen prices, reservation and usage | Survives deletion of its attempt and turn |
| `decision_payloads` | Private evidence and answers for a call | Fleet deletion removes the payload and keeps the accounting record. |
| `checkpoints` | What a lane plans to save and which version it can restore | Every checkpoint has a `lane_id` in `exec.lanes` (`chat`, `task` or `subagent`). |
| `checkpoint_heads` | Latest recovery point for a turn | Look up `turn_id`. When present, `head_checkpoint_id` points to the saved checkpoint. |
| `checkpoint_pages` | Immutable manifest pages | Owned by a checkpoint or a base |
| `checkpoint_bases` | A verified repository base kept on its own | Outlives its first task |
| `checkpoint_objects` | Encryption details for each stored object, including the cipher and nonce | Keys stay outside this table. Deleting a row queues the remote object for removal. |
| `checkpoint_object_refs` | Links from checkpoints and repository bases to stored objects | These links never change. Garbage collection skips any object with a link. |
| `checkpoint_pins` | A temporary hold that protects a checkpoint during capture or restore | `ck_checkpoint_pins_shape` |
| `checkpoint_purges` | Remote objects awaiting deletion | No foreign key to the former owner |

If a revoked runner won't retire, check `exec.attempts` for live runs and rows where `billed_at IS NULL`.
`delete_runner_if_in_state.sql` blocks retirement in either case.
The index `idx_attempts_runner_id_unbilled` helps it find attempts that still need a final runtime charge.

For run counts by runner, use the metric `agentsfleet_runner_runs_total`.

### connector

| Table | Purpose |
|---|---|
| `installs` | A Slack team or GitHub installation connected to a workspace. The vault holds the credentials. |
| `person_links` | A Slack identity linked to a workspace member through OAuth. Removing the installation removes the link. |
| `channels` | The Slack channel that receives a fleet's notices |
| `integration_grants` | A fleet's request for a secret or integration and a person's answer. `UNIQUE (fleet_id, service)`. |
| `mcp_servers` | Remote Model Context Protocol servers a workspace connects to over HTTPS. `secret_name` identifies the token in the vault. |
| `oauth_nonces` | Digest of a single-use OAuth state value. `DELETE … RETURNING` consumes it. |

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
| `wallets` | Tenant balance and credit set aside for running work (`balance_nanos`, `reserved_nanos`) | Available credit equals `balance_nanos - reserved_nanos`. A negative balance means the tenant owes money. |
| `usage_events` | Immutable usage records for model calls, decisions and run time | `UNIQUE (run_id, kind, seq)` prevents duplicate charges. `attempt_opened` marks the start of an attempt. |
| `usage_settlement_queue` | Pending charges linked to `usage_events` by `event_id` | `billing.settle_usage_events` claims rows with `FOR UPDATE SKIP LOCKED` and deletes them after settlement. |
| `credit_tranches` | Credit leased to each daemon replica for 30 seconds by default | Leases count toward `wallets.reserved_nanos` until they expire or run out. |
| `credit_holds` | Credit reserved per attempt for low balances (under $10 by default) | Holds count toward `wallets.reserved_nanos` until the attempt's events settle. |
| `usage_daily` | Usage and run counts per tenant, day, fleet and model | `billing.settle_usage_events` updates these totals in batches. You can rebuild them from `usage_events`. |

Usage events and daily totals survive account deletion.
Deleting the account removes its wallet, credit tranches and holds.
See [billing](billing.md) for how the daemon records and settles charges.

### vault and memory

| Table | Purpose |
|---|---|
| `vault.secrets` | One encrypted secret per workspace and key name |
| `memory.entries` | Facts a fleet remembers across turns |
| `memory.ingest_jobs` | Settled turns awaiting fact extraction, with one job per fleet and turn |

Only `memory_runtime` can access the memory tables at runtime.
The API switches to that role inside the transaction.

### Deletion matrix

- **Deleting a user** removes their memberships, command-line credentials and invitations they sent.
  Invitations they accepted lose the reference to them.
  Tenant API keys and usage events survive.
- **Purging a fleet** removes lanes, active attempts, messages, inbox rows, tool items, roles, tasks, gates, deliveries, schedules, triggers, grants, channels, memory and checkpoints.
  Settled attempts, usage events, retry receipts, decision records, publication records and repository bases survive.
  The purge clears private publication targets and leaves unreferenced objects for garbage collection.
- **Deleting a workspace** purges its fleets and removes its installations, MCP servers, secrets, private repository bases, pages and checkpoint objects.
  Usage events, retry receipts and publication records survive.
  `runner.checkpoint_purges` tracks each remote deletion until storage confirms it.
- **Erasing an account** removes the tenant's workspaces, memberships, invites, API keys, tenant models and users who had that account as their home tenant.
  It also removes the wallet, credit tranches, holds, runners, connections and runner history.
  Usage events, daily totals and settled attempts survive.
- **Retiring a revoked runner** removes its connections, parked sandbox records and history.
  Usage events and settled attempts remain, with `exec.attempts.runner_id` set to NULL.
- **Device sessions and OAuth nonces** follow different rules.
  An expired session still has a row, but the daemon refuses to use it.
  The daemon deletes an OAuth nonce when it consumes it.

## Limits

- A command-line credential identifies a user through `identity.cli_credentials.user_id`.
  `identity.users.home_tenant_id` identifies their personal account.
  Check `identity.memberships` for access to a tenant.
- Postgres enforces no foreign key on `fleet.approval_gates.turn_id` or `thread.deliveries.turn_id`.
- Settled attempts and runner history have no automatic expiry.
  Deleting a runner removes its history.

## Related

- [Thread model](thread_model.md) describes the conversation tables column by column.
- [Billing](billing.md) follows a charge from the run to the wallet.
- [Checkpoints](checkpoints.md) explains how the daemon saves and restores work.
- The [SQL standard](../../.orly/standards/domains/sql.md) covers schema and query rules.
