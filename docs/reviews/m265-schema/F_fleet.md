# F — Fleet, durable tasks, billing, memory

Repository `agentsfleet` at `3878295b4` (main). Read-only review: nothing was run, built or queried.
**Every count below is static, read from source.** A round trip (RT) is one statement sent by the
daemon; `BEGIN` and `COMMIT` are one RT each; a savepoint pair is two. Statements a trigger runs
inside Postgres are not round trips and are counted separately. FK = foreign key, PK = primary key,
CTE = common table expression. Paths are relative to `rustd/crates/daemon/` unless they start with
`rustd/` or `.orly/`. `unverified:` marks what was not read, with what would settle it.

---

## 1. Answer first

1. **Structural, FS1:** `durable_task_inputs` merges into `durable_task_items`, both retry receipts move to one receipt table, the items ↔ tasks FK cycle goes: −6 indexes, −2 RT and −1 row per steer.
2. **Structural, FS2:** `run_id` becomes the ledger key (the one-valued `work_type`/`work_id` pair and the never-filled `run_id` go), `runs_daily` folds into `usage_daily`: N + 4 → 4 trigger statements per metering insert.
3. **Structural, FS3–FS5:** a gate names its grant by FK, not JSON keys; one `(fleet_id, workspace_id)` FK rule for every fleet child, so ownership probes fold away; `thread.threads` keyed once; a definer trigger becomes a composite FK.
4. **Fattest path:** task input acceptance is 25 statements / 31 RT for one steer; F5 makes it 18 / 22, and 14 / 18 with F2.
5. **Task guard** 4 → 2 statements on every task call (F2); **task settle** 3–4 UPDATEs of one row → 1 (F3); **task run issue** −2 RT (F1).
6. **Per-run renewal of a task run** 11 statements / 13 RT → 7 / 9 (F4): it reads the price book twice past an existing cache and re-locks a row it holds.
7. **Memory load** 5–6 RT → 1 (F7); **memory save** N + 10 → 10 RT (F8); **fleet read** 7–8 → 4–5 RT (F9).
8. **UUIDv7:** every minted id column is `UUID` and only `entropy.uuid7` mints. Three breaks: `fleets.model_ref` TEXT with a `::text` cast (F11), `approval_gates.evidence.run_id` JSON text with a `::uuid` cast (F12), `usage_lines.run_id` never filled (FS2). No CHECK enforces v7, as SQL-ID requires.
9. **FKs:** every declared one is valid. Missing or unexplained: `approval_gates.turn_id`, `triggers.workspace_id`. One cycle and one duplicated key go with FS1.
10. `fleet.durable_task_person_allowed` is **not** on run issue. It costs 3 + 2N index probes on every guard of a task run and twice per decision reservation (F16; FS1 halves the walk).

---

## 2. UUIDv7 adherence

How identity is enforced, so the table reads right:

- `Uuid7::parse` refuses anything but lowercase dashed hex with version nibble `7` and an RFC 4122
  variant (`rustd/crates/foundation/af_core/src/id.rs:71-83`, offsets at `:54-57`). An id the wire
  hands in is therefore v7 by shape before it is bound.
- **No CHECK enforces version 7** anywhere in my schema files: `grep -n "CHECK"` over
  `afd_db/schema/2026*_{fleet,billing,memory,model}_*.sql`, filtered for `uuid|version`, returns only
  the two `resource_version > 0` checks (`20261108122800_fleet_schedules.sql:22`,
  `20261108125000_fleet_durable_tasks.sql:13`). That is the rule, not a gap: SQL-ID forbids a
  version CHECK (`.orly/standards/domains/sql.md:189,193`).
- **No other generator.** `grep -rnE "gen_random_uuid|uuid_generate|new_v4|Uuid::now_v7"` over
  `rustd/crates` and `rustd/guffbolt` returns one line, a test:
  `afd_db/tests/integration_uuid_text.rs:39`. No schema `DEFAULT` mints an id.
- **No static string in my schemas.** `grep -n "DEFAULT"` over the same files returns two boolean
  defaults only (`20261108122600_fleet_approval_gates.sql:24`,
  `20261108121100_model_platform_models.sql:20`); no `CHECK (col IN (...))`.

| table.column | type | minted by | v7? | TEXT id or cast? | verdict |
|---|---|---|---|---|---|
| `fleet.fleets.id` | UUID | `afd_fleet_lifecycle/src/creation/mod.rs:74-76`, called at `creation/create.rs:101` | yes | no | adheres |
| `fleet.fleets.workspace_id`, `.tenant_id` | UUID | copies; minted at `afd_tenant/src/signup/mod.rs:185,188` | yes | no | adheres |
| **`fleet.fleets.model_ref`** | **TEXT** | holds a `model.tenant_models.id` as text, or the word `platform-default` (`afd_credential/src/provider/registered/mod.rs:21`, parsed back with `Uuid7::parse` at `:131-138`) | value is v7 | **TEXT id; `m.id::text` at `afd_fleet_lifecycle/src/creation/sql/default_model.sql:5`; `e.id::text AS reference` at `afd_credential/src/catalogue/sql/page.sql:2`** | **violates → F11** |
| `fleet.durable_tasks.id` | UUID | `afd_fleet/src/durable_task/accept/prepare.rs:28` | yes | no | adheres |
| `fleet.durable_tasks.fleet_id`, `.workspace_id`, `.tenant_id` | UUID | copies | yes | no | adheres |
| `fleet.durable_tasks.originating_durable_task_item_id` | UUID | the item id, `accept/prepare.rs:24` | yes | no | adheres |
| `fleet.durable_tasks.checkpoint_id` | UUID | checkpoint reviewer's column | — | no | not reviewed here |
| `fleet.durable_task_items.id` | UUID | `accept/prepare.rs:24` | yes | no | adheres |
| `fleet.durable_task_items.turn_id` | UUID | opaque copy of a turn id (`20261108124900_fleet_durable_task_items.sql:1`) | yes | no | adheres |
| `fleet.durable_task_items.durable_task_id` | UUID | copy | yes | no | adheres |
| `fleet.durable_task_items.operation_id` | UUID | the runner's retry key, parsed at the boundary (`guard::wire`) | yes, by shape | no | adheres; **breaks SQL-RETRYKEY** (`sql.md:145-150`): a retry key with its `request_digest` on an entity row → FS1 |
| `fleet.durable_task_inputs.id` | UUID | bound as the item's id: `$1` fills both `id` and `durable_task_item_id` (`accept/sql/input.sql:1-2`) | yes | no | adheres; parent-keyed row |
| `fleet.durable_task_inputs.durable_task_item_id` | UUID | same value as `id`, always | yes | no | adheres; **redundant → F15** |
| `fleet.durable_task_inputs.operation_id` | UUID | runner retry key | yes, by shape | no | adheres; same SQL-RETRYKEY note |
| `fleet.durable_task_effects.id` | UUID | `durable_task/effects/allocate.rs:71` | yes | no | adheres |
| `fleet.durable_task_effects.{durable_task_id, fleet_id, workspace_id, source_item_id, original_run_id, original_runner_id}` | UUID | opaque copies, no FK by design (`20261108125900_fleet_durable_task_effects.sql:3-4`) | yes | no | adheres |
| `fleet.durable_task_effects.operation_id` | UUID | runner retry key, `effects/allocate.rs:50` | yes, by shape | no | adheres |
| `fleet.durable_task_effects.github_repository_id`, `.github_installation_id` | BIGINT | external (GitHub) | n/a | no | adheres |
| `fleet.approval_gates.id` | UUID | question: `afd_fleet/src/run/commit/question.rs:60`; grant card: `afd_approval/src/request/mod.rs:291-292` | yes | no | adheres |
| `fleet.approval_gates.action_id` | UUID | `question.rs:61`; `request/mod.rs:291-292` | yes | reused as a TEXT turn key (`afd_approval/src/inbox/resolve/mod.rs:213`) | adheres; not unique by design (`afd_approval/src/sql/resolve_gate.sql:6`) |
| `fleet.approval_gates.fleet_id`, `.workspace_id`, `.turn_id`, `.active_grant_id` | UUID | copies | yes | no | adheres |
| `fleet.approval_gates.resolved_by` | TEXT | the person's OpenID Connect (OIDC) subject (`resolve_gate.sql:45-47`) or a connection's name (`inbox/resolve/stood.rs:36-38`) | external | no | adheres |
| **`fleet.approval_gates.evidence -> 'run_id'`** | **JSON string** | a minted run id written as text (`afd_approval/src/request/mod.rs:169`) | value is v7 | **id in a JSON key; `(g.evidence->>'run_id')::uuid` at `afd_fleet/src/run/sql/history/select_access_asking_turn.sql:8`** | **violates → F12** |
| `fleet.schedules.id` | UUID | `afd_cron/src/store/mod.rs:105-106` (`store/create.rs:60`), or the runner's call item when keyed (`store/create.rs:59`) | yes | no | adheres |
| `fleet.schedules.provider_schedule_id` | TEXT | the key the external scheduler is addressed by; it is the row's own id as text when the caller names none (`store/create.rs:213`), replaced on sync (`afd_cron/src/sql/finalize_success.sql:7`) | external key | no cast in SQL | adheres as a key; note the value can equal `id` as text |
| `fleet.schedules.sync_token` | UUID | passed in as `&Uuid7` (`store/create.rs:37`) | yes, by type | no | adheres. unverified: the minting line in the calling handler; `grep -rn "\.create(" afd_api_*/src` settles it |
| `fleet.triggers.id` | UUID | the runner's call `item_id`, parsed at `afd_api_runner/src/handler/runner/trigger.rs:76` (`handler/runner/effect.rs:50-52`), written at `afd_fleet/src/run/trigger.rs:93-95` | yes, by shape | no | adheres; minted on the runner, keyed create |
| `fleet.triggers.fleet_id`, `.workspace_id` | UUID | copies | yes | no | adheres |
| `fleet.triggers.secret_name` | TEXT | vault key name | n/a | no | adheres |
| `fleet.activity_counters.fleet_id` | UUID PK | parent-keyed | yes | no | adheres (SQL-ID exception, `sql.md:196`) |
| `billing.wallets.tenant_id` | UUID PK | `afd_tenant/src/signup/mod.rs:185` | yes | no | adheres; parent-keyed |
| `billing.usage_lines.id` | UUID | `afd_billing/src/ledger/lines.rs:41-45`; batch `afd_fleet/src/run/renew/batch/columns.rs:64,70`; report binds `$14::uuid[]`, `$26` (`afd_fleet/src/run/sql/commit_report.sql:127,133`) | yes | no | adheres. unverified: the report's minting line; the bind site in `run/commit/` settles it |
| `billing.usage_lines.work_id` | UUID | the run id (`commit_report.sql:116`, `renew_batch.sql:140`) | yes | no | adheres |
| `billing.usage_lines.{tenant_id, workspace_id, fleet_id, turn_id, platform_model_price_id}` | UUID | opaque copies, no FK by design (`20261108124600_billing_usage_lines.sql:2-3`) | yes | no | adheres |
| **`billing.usage_lines.run_id`** | UUID | **never written**: literal `NULL` at `commit_report.sql:117` and `renew_batch.sql:141`; absent from the column list at `afd_billing/src/ledger/sql/insert_lines.sql:3-7` | n/a | no | **dead column → FS2** (F14 is the small step) |
| `billing.usage_daily`, `billing.runs_daily` | no id | natural key `UNIQUE NULLS NOT DISTINCT (tenant_id, day, work_type, fleet_id[, model])` | n/a | no | natural-key exception; no PK because `fleet_id` is nullable |
| `memory.entries.id` | UUID | `afd_memory/src/postgres/write.rs:61` | yes | no | adheres; a fresh id is minted and discarded on every overwrite (`afd_memory/src/sql/upsert_entry.sql`, `ON CONFLICT (fleet_id, key) DO UPDATE`) |
| `memory.entries.fleet_id`, `.workspace_id` | UUID | copies | yes | no | adheres |
| `model.platform_models.id` | UUID | `afd_admin/src/model.rs:150` | yes | no | adheres |
| `model.platform_models.decision_revision_id` | UUID | copy | yes | no | adheres |
| `model.decision_revisions.id` | UUID | `afd_admin/src/decision_revision.rs:25` | yes | no | adheres |
| `model.platform_model_prices.id` | UUID | `afd_admin/src/catalogue.rs:284` | yes | no | adheres |
| `model.revision.id` | SMALLINT | pinned singleton (`CHECK id = 1`) | n/a | no | SQL-ID exception (`sql.md:197`) |
| `model.platform_defaults.provider` | TEXT PK | natural key | n/a | no | SQL-ID exception, named at `sql.md:197` |
| `model.platform_defaults.source_workspace_id`, `.platform_model_id` | UUID | copies | yes | no | adheres |
| `model.tenant_models.id` | UUID | `afd_credential/src/provider/activate/mod.rs:296` | yes | rendered to TEXT by its two readers above | adheres in its own table; **leaks as TEXT into `fleet.fleets.model_ref`** |
| `model.tenant_models.secret_ref` | TEXT | vault key name | n/a | no | adheres |

Ids carried inside TEXT keys (allowed as keys, listed for the thread reviewer because they land in
`thread.turns.producer_key`, `thread.turns.actor` and `thread.replay_receipts.scope`):

| where | text | source |
|---|---|---|
| fleet create receipt scope | `<workspace>:fleet:create:<person>` | `afd_fleet_lifecycle/src/creation/create.rs:132` |
| fleet create turn key | `<fleet>:<operation>` | `creation/create.rs:262` |
| schedule fire key | `<fleet>:<schedule>:<fire id>` | `afd_cron/src/fire/mod.rs:120` |
| schedule actor | `cron:<schedule>` | `afd_cron/src/fire/mod.rs:49` |
| gate answer turn key | the action id as text | `afd_approval/src/inbox/resolve/mod.rs:213` |
| gate answer actor | `continuation:<turn>` | `afd_approval/src/inbox/resolve/mod.rs:202` |

Casts that are **not** violations (a typed NULL test or an array bind, never text ↔ id):
`durable_task/decision/sql/issue.sql:46,61,84,100,103`, `afd_billing/src/report/sql/aggregates.sql:11,22`,
`afd_billing/src/ledger/sql/insert_lines.sql:11-13`, `afd_approval/src/sql/select_gate_page.sql:20`,
`afd_fleet_ops/src/sql/select_runner_run_page.sql:45` (a text filter on a name).

---

## 3. FK validity

The structural fixes for the rows marked below are FS1 (the cycle and the duplicated key), FS3
(gate → grant), FS4 (workspace copies) and FS5 (thread key, decision pointer) in section 5.

| constraint | columns → referenced | on delete | valid? | issue |
|---|---|---|---|---|
| `fk_fleets_workspace_tenant` (`20261108121900_fleet_fleets.sql:23-25`) | `fleets(workspace_id, tenant_id)` → `identity.workspaces(id, tenant_id)` | CASCADE | yes | none; indexes at `:32`, `:35` lead with `workspace_id` |
| `fk_durable_tasks_fleet_scope` (`20261108125000_fleet_durable_tasks.sql:36-37`) | `durable_tasks(fleet_id, workspace_id, tenant_id)` → `fleets(id, workspace_id, tenant_id)` | CASCADE | yes | none; `fleet_id` indexed (`:69`). The scan's "`tenant_id` is write-only" is wrong: this FK needs it |
| `fk_durable_tasks_item` (`:38-39`) | `durable_tasks(originating_durable_task_item_id, fleet_id, workspace_id)` → `durable_task_items(id, fleet_id, workspace_id)` | CASCADE | yes | none; covered by `uq_durable_tasks_originating_item` (`:40`) |
| `fk_durable_task_items_durable_task_scope` (`:80-84`) | `durable_task_items(durable_task_id, fleet_id, workspace_id)` → `durable_tasks(id, fleet_id, workspace_id)` | NO ACTION, DEFERRABLE INITIALLY DEFERRED | yes | closes the cycle, as SQL allows. NO ACTION is safe because nothing deletes a task alone: `grep -rnE "DELETE FROM fleet\.durable_task"` over `rustd/crates/**/*.sql` returns nothing outside fixtures |
| items `fleet_id` (`20261108124900_fleet_durable_task_items.sql:23-24`) | `durable_task_items(fleet_id)` → `fleets(id)` | CASCADE | yes | `workspace_id` is not tied to the fleet's workspace for an item that has no task yet (low) |
| items `turn_id` | none | — | yes | deliberately missing and explained in the slot (`:1`), per SQL-FKNAME |
| inputs → tasks (`20261108125200_fleet_durable_task_inputs.sql:19-20`) | `inputs(durable_task_id, fleet_id, workspace_id)` → `durable_tasks(id, fleet_id, workspace_id)` | CASCADE | yes | none |
| inputs → items (`:21-22`) | `inputs(durable_task_item_id, fleet_id, workspace_id)` → `durable_task_items(id, fleet_id, workspace_id)` | CASCADE | yes | **redundant column**: it always equals `inputs.id` (F15) |
| effects | none | — | yes | none by design, explained (`20261108125900_fleet_durable_task_effects.sql:3-4`); `trg_durable_tasks_purge_effect_target` clears `target` on a task's delete |
| gates `fleet_id` (`20261108122600_fleet_approval_gates.sql:7`) | `approval_gates(fleet_id)` → `fleets(id)` | CASCADE | yes | none |
| gates `workspace_id` (`:8`) | `approval_gates(workspace_id)` → `identity.workspaces(id)` | CASCADE | yes | second cascade path to the same rows; nothing proves it is the fleet's workspace (no composite) |
| gates `active_grant_id` (`:10`) | `approval_gates(active_grant_id)` → `connector.integration_grants(id)` | NO ACTION | yes | covered by `uq_approval_gates_active_grant_id`; a grant goes only with its fleet (`integration_grants.fleet_id` CASCADE, `*_connector_integration_grants.sql:11`), and so does the gate |
| **gates `turn_id` (`:9`)** | none | — | **missing or unexplained** | `thread.turns.id` is a plain PK (`20261108125100_thread_turns.sql:9`) and both rows die with the fleet, so an FK would hold; the header (`:1-4`) does not say why there is none (SQL-FKNAME) |
| schedules `fleet_id` | `schedules(fleet_id)` → `fleets(id)` | CASCADE | yes | none |
| triggers `fleet_id` (`20261124191105_fleet_triggers.sql`) | `triggers(fleet_id)` → `fleets(id)` | CASCADE | yes | none |
| **triggers `workspace_id`** | none | — | **should exist** | every delivery route filters on this copy; nothing proves it is the fleet's workspace. A composite `(fleet_id, workspace_id)` → `fleets` needs a `UNIQUE (id, workspace_id)` there (today only the three-column `uq_fleets_id_workspace_id_tenant_id`, `fleet_fleets.sql:27`) |
| `activity_counters.fleet_id` | → `fleets(id)` | CASCADE | yes | none |
| `billing.wallets.tenant_id` | → `identity.tenants(id)` | CASCADE | yes | **check against SQL-ERASE** (`sql.md:168-173`): a balance cascades from an erasable owner. Owner's call; the lines themselves do not cascade |
| `billing.usage_lines`, `usage_daily`, `runs_daily` | none | — | yes | none by design for lines (`billing_usage_lines.sql:2-3`). unverified: that the two daily files state the same; reading their headers settles it |
| `memory.entries.fleet_id` | → `fleets(id)` | CASCADE | yes | none |
| `memory.entries.workspace_id` | → `identity.workspaces(id)` | CASCADE | yes | the only index on `workspace_id` is partial (`WHERE workspace_visible`), so the workspace delete's FK action scans the table (low; a workspace delete is rare) |
| `model.decision_revisions.platform_model_id` | → `platform_models(id)` | CASCADE | yes | none |
| `fk_platform_models_decision_revision` | `platform_models(decision_revision_id)` → `decision_revisions(id)` | NO ACTION, DEFERRABLE INITIALLY DEFERRED | yes | referencing column unindexed (tiny table); ownership is a constraint trigger where `decision_revisions`' `UNIQUE (id, platform_model_id)` would carry a composite FK. unverified: why a trigger; the schema comment beside it settles it |
| `platform_model_prices.platform_model_id` | → `platform_models(id)` | CASCADE | yes | none |
| prices `(decision_revision_id, platform_model_id)` | → `decision_revisions(id, platform_model_id)` | CASCADE | yes | none |
| `platform_defaults.source_workspace_id` | → `identity.workspaces(id)` | NO ACTION | yes | unindexed; blocks deleting a workspace that is a default's source (one row per provider) |
| `platform_defaults.platform_model_id` | → `platform_models(id)` | RESTRICT | yes | none |
| `tenant_models.tenant_id` | → `identity.tenants(id)` | CASCADE | yes | none |
| `tenant_models(workspace_id, tenant_id)` | → `identity.workspaces(id, tenant_id)` | SET NULL (`workspace_id`) | yes | none |
| **`fleets.model_ref` → `tenant_models(id)`** | — | — | **cannot exist** | the column is TEXT; a deleted model entry leaves a fleet pointing at nothing (F11) |

---

## 4. Normalization verdict per table

| table | verdict | why, with the statement it saves or costs |
|---|---|---|
| `fleet.fleets` | normalize one column | `model_ref` TEXT → `tenant_model_id UUID` (F11): removes two `::text` casts and lets an FK exist. Everything else leave |
| `fleet.durable_tasks` | leave (already the denormalized head) | counters, wait state and checkpoint pointer on one row is what makes one-statement transitions possible; the cost today is 3–4 UPDATEs of it per settle, fixed by F3 without a schema change |
| `fleet.durable_task_items` | normalize the receipts out, absorb inputs | FS1: receipts in one table keyed `(fleet_id, operation_id)`; the receipt write stays one statement, the replay read drops from 4 probes to 2 |
| `fleet.durable_task_inputs` | merge into items | same key and lifetime as its item: FS1 removes the table (−1 insert per steer); F15 is the small step |
| `fleet.durable_task_effects` | leave | opaque receipt that outlives its task. `source_item_id`, `github_repository_id`, `github_installation_id` have no reading statement under `rustd/crates/**/*.sql` (grep per column); they are audit-only |
| `fleet.approval_gates` | normalize keys out of JSON | the grant link → `grant_id` (FS3); `evidence.run_id`, `.call_number` → typed columns (F12). `resolved_by_name` is a name-at-answer copy: leave |
| `fleet.schedules` | add `workspace_id` | the only fleet child with no workspace, so its handlers prove the fleet first (FS4); create has 2–3 foldable reads (F13) |
| `fleet.triggers` | leave; prove the copy | rows not a column is right (three routes read them); `workspace_id` saves a join per delivery and gets its composite FK in FS4 |
| `fleet.activity_counters` | leave | trigger-kept counter; saves a `count(*)` per fleet read |
| `billing.wallets` | leave | one row per tenant |
| `billing.usage_lines` | normalize the key | `(work_type, work_id)` with a dead `run_id` → `run_id` (FS2). `fleet_name` copy is correct for money that outlives the fleet |
| `billing.usage_daily`, `billing.runs_daily` | keep the rollup, merge the two | a deliberate denormalization the report reads (`afd_billing/src/report/sql/aggregates.sql`); `runs_daily`'s key is a prefix of `usage_daily`'s, so FS2 folds it in: −1 trigger statement per insert, −1 table per report |
| `memory.entries` | leave | `workspace_id` copy with its stated reason saves a join on the shared-memory read |
| `model.*` | leave | catalogue tables read through a version-keyed cache on the batch path |

---

## 5. Proposals

### Structural refactors (FS1–FS5)

The owner's steer: change the shape so the system is simpler to build, beyond trimming statements.
These five edit schema files in place; nothing is in production, so no migration and no alias. Each
names the statements and constraints that stop existing. FS1 and FS2 are the large ones.

```
What changes shape

  TASK INTAKE (FS1)                       BEFORE                              AFTER
    durable_tasks ◀──cascade── items        tasks ⇄ items (cycle, deferred FK)   items ──▶ tasks
    items ◀── inputs (same id twice)        inputs: own table, 5 indexes         inputs are items with a sequence
    receipts on items and on inputs         two receipt homes, 4-arm replay      one receipt table, PK probe

  USAGE LEDGER (FS2)
    usage_lines(work_type, work_id, run_id) run_id always NULL                   usage_lines(run_id)
    usage_daily + runs_daily                2 rollups, 4 trigger functions       1 rollup, 1 trigger function

  GATE ─▶ GRANT (FS3)                     joined through JSON text             joined through grant_id

  SCOPE (FS4)                             5 ways to carry a workspace          one composite FK to fleets

  KEYS (FS5)                              threads.id = threads.fleet_id by CHECK   one key
                                          pointer guarded by a definer trigger     composite FK
```

### FS1. Task intake: inputs merge into items, receipts get their own table, the cycle goes
Path and frequency: per accepted steer, per new task, per input receipt, and per guard (the person check walks these rows)
BEFORE  (schema `afd_db/schema/20261108124900_fleet_durable_task_items.sql:6-59`, `20261108125000_fleet_durable_tasks.sql:38-40,80-84`, `20261108125200_fleet_durable_task_inputs.sql:6-32`; writers `afd_fleet/src/durable_task/accept/write.rs:27-78`, `accept/input.rs:88-128`, `input_receipt/sql/{replay,insert,applied}.sql`)
```
  Shape
    durable_tasks.originating_durable_task_item_id ──CASCADE─────────────▶ durable_task_items.id
    durable_task_items.durable_task_id ──DEFERRED, added by ALTER────────▶ durable_tasks.id      (cycle)
    durable_task_inputs.id = durable_task_inputs.durable_task_item_id ───▶ durable_task_items.id
    reply receipt on items (mode, operation_id, request_digest, response_text); apply receipt on inputs
    tables: tasks, items, inputs · 12 indexes (items 6, inputs 5, tasks' originating unique) ·
    4 refuse triggers · 1 deferred FK · a column-level UPDATE grant on an "immutable" table

  One steer, the write part
  #  statement file              touches                    lock          RT
  1  sql/insert_item             durable_task_items         new row       1    5 index entries
  2  sql/lock_durable_task       durable_tasks              FOR UPDATE    1
  3  accept/sql/input_cursor     durable_tasks              same row      1
  4  accept/sql/input            durable_task_inputs        new row       1    4 index entries
  Σ  4 statements · 4 round trips · 2 rows · 9 index entries

  One receipt
  5  input_receipt/sql/replay    items and inputs, 4-arm UNION ALL        1    4 probes over 2 tables
  6  input_receipt/sql/insert    UPDATE durable_task_items (reply)        1    a new version of the item
     or .../applied              UPDATE durable_task_inputs (apply)            or of the input
```
AFTER
```
  Shape
    durable_task_items.durable_task_id ──plain FK, in the items file──▶ durable_tasks.id     (no cycle)
    durable_task_items gains sequence, accepted_text, interpretation:
        sequence 0 = the item that created the task · 1..n = its steers · NULL = an item that only names it
    UNIQUE (durable_task_id, sequence) replaces uq_durable_tasks_originating_item and the inputs' sequence unique
    fleet.durable_task_receipts: PRIMARY KEY (fleet_id, operation_id), item_id, mode, request_digest,
        response_text; UNIQUE (item_id, mode); item_id ──CASCADE──▶ durable_task_items.id
    tables: tasks, items, receipts · 6 indexes (items 4, receipts 2) · 2 refuse triggers ·
    0 deferred FKs · items insert-only, no UPDATE grant

  One steer, the write part
  1  sql/lock_durable_task       durable_tasks              FOR UPDATE    1
  2  accept/sql/input_cursor     UPDATE … RETURNING input_sequence → INSERT the item with it      1    4 index entries
  Σ  2 statements · 2 round trips · 1 row · 4 index entries

  One receipt
  3  replay                      receipts by PK, then by (item_id, mode)  1    2 probes, 1 table
  4  INSERT INTO fleet.durable_task_receipts                              1    no new version of the item
```
```
ASCII flow
  BEFORE  turn ─▶ item ─┬─▶ task (originating_item ─▶ item, item ─▶ task: both directions stored)
                        └─▶ input (id = item id, item id again) ─▶ task
                        receipts: item.operation_id │ input.operation_id   (looked up "beside" each other)
  AFTER   turn ─▶ item(sequence) ─▶ task
                    └─▶ receipt(fleet_id, operation_id)
```
Bloat: one relationship stored in both directions, which is the only reason the schema needs a
deferred FK and an `ALTER`; a 1:1 table whose key is its parent's key written twice
(`accept/sql/input.sql:1-2`); two homes for one kind of receipt, so the replay read is four arms over
two tables (`input_receipt/sql/replay.sql:4-17`) and the two partial uniques are "checked beside"
each other in prose (`fleet_durable_task_items.sql:36`, `fleet_durable_task_inputs.sql:31`) because no
single constraint spans them; an immutable table that still grants `UPDATE` on five columns
(`fleet_durable_task_items.sql:58-59`).
Saving: −2 round trips, −1 row and −5 index entries per accepted steer (F5 already takes one of the
two round trips; do not add them). Receipt replay 4 probes → 2. The person check
(`20261108131900_connector_person_links.sql:48-60`) walks one index range over
`(durable_task_id, sequence)` in place of origin + N inputs + N items: 3 + 2N probes → about 2 + N.
Whole files that stop existing: the inputs schema file, `accept/sql/input.sql`,
`input_receipt/sql/applied.sql`; `input_receipt/sql/insert.sql` becomes an `INSERT`.
FK check: gone — `fk_durable_tasks_item`, the deferred `fk_durable_task_items_durable_task_scope`,
both inputs FKs. New — items `(durable_task_id, fleet_id, workspace_id)` → `durable_tasks` on the
existing `uq_durable_tasks_id_scope` (`fleet_durable_tasks.sql:41`), immediate; receipts `item_id` →
items, CASCADE. The items file must then sort after the tasks file; before production that is a rename.
UUIDv7: the item id (`accept/prepare.rs:24`) is the one minted id and is no longer written twice;
receipts are keyed by the runner's `operation_id`, v7 by shape. This resolves F15 and the
SQL-RETRYKEY finding in section 2.
Why safe / risk: high by width, not by depth: at least 15 statement files and one SQL function name
the two tables (`accept/sql/input_origin.sql`, `input_receipt/sql/{answers,item,insert,replay,has_answer}.sql`,
`effects/sql/target.sql`, `decision/sql/overage.sql`,
`sql/{recovered_interpretations,replay,insert_item,accepted_inputs,control_origin}.sql`, the inputs
statements). Invariants: (1) `sequence` is still allocated under the task lock
(`accept/sql/input_cursor.sql:1-6`); (2) `UNIQUE (durable_task_id, sequence)` gives one originator
per task, as `uq_durable_tasks_originating_item` did; (3) items become insert-only, so SQL-IMMUTABLE
holds in full; (4) a retry is found by `(fleet_id, operation_id)` on one table. One deviation for the
owner: SQL-RETRYKEY's example receipt has no FK (`sql.md:149`); this one cascades from its item
because it holds the private reply, which today "goes with the item"
(`fleet_durable_task_items.sql:4-5`). unverified: items that name a task without creating or
steering it keep `sequence` NULL here; the plan item actions in `af_wire::durable_task` settle
whether they need more.
Test: `integration_durable_tasks`, counted with `rustd/crates/daemon/afd_db/src/test_util/statements.rs`:
a `Window` around one steer with `Ran::calls_containing("INSERT INTO fleet.durable_task") == 1`; a
schema case asserting no table `fleet.durable_task_inputs` and no deferrable constraint in schema
`fleet`; a replay case where a repeated operation answers the first receipt and a second operation
on the same item and mode is refused.
Sign-off: ☐ yes ☐ no

### FS2. Usage ledger: `run_id` is the key, one rollup, one trigger
Path and frequency: per metering insert (every renewal with usage, every run report); per charges report
BEFORE  (schema `afd_db/schema/20261108124600_billing_usage_lines.sql:5-16,68-71,95-97`, `20261108124610_billing_usage_daily.sql:4-59`, `20261108124620_billing_runs_daily.sql:4-46`; reader `afd_billing/src/report/sql/aggregates.sql:8-30`)
```
  Shape
    usage_lines(work_type TEXT, work_id UUID, run_id UUID)   UNIQUE (work_type, work_id, kind, seq)
        work_type has one value: WorkKey has one variant (afd_billing/src/biller/mod.rs:38-41) and the
        schema says "the only kind" (billing_usage_lines.sql:4); run_id is never filled
    usage_daily  UNIQUE (tenant_id, day, work_type, fleet_id, model)
    runs_daily   UNIQUE (tenant_id, day, work_type, fleet_id)
    4 trigger functions on one INSERT: 1 per row, 3 per statement

  #  what one INSERT of N lines runs       touches                               lock              RT
  1  INSERT INTO billing.usage_lines       N rows                                                  1
  –  trg_usage_lines_bump_budget (row)     fleet.activity_counters               same row ×N       0   N statements
  –  trg_usage_lines_add_daily             billing.usage_daily                   rows              0   1
  –  trg_usage_lines_count_runs            billing.runs_daily, probes usage_lines rows             0   1
  –  trg_usage_lines_debit_wallets         billing.wallets                       NO KEY UPDATE     0   2
  Σ  1 round trip · N + 4 trigger statements · 3 derived tables written

  The charges report
  2  report/sql/aggregates                 usage_daily (cells) + runs_daily (runs), UNION ALL      1   2 tables
```
AFTER
```
  Shape
    usage_lines(run_id UUID NOT NULL)                         UNIQUE (run_id, kind, seq)
    usage_daily  UNIQUE (tenant_id, day, fleet_id, model), with run_count
    runs_daily   gone
    1 trigger function, per statement: daily upsert with run_count · grouped counter upsert ·
    wallet lock · wallet update

  1  INSERT INTO billing.usage_lines       N rows                                                  1
  –  trg_usage_lines_settle (statement)    usage_daily, activity_counters, wallets                 0   4
  Σ  1 round trip · 4 trigger statements, whatever N is · 2 derived tables written

  2  report/sql/aggregates                 usage_daily only                                        1   1 table
```
```
ASCII flow
  BEFORE  lines(work_type, work_id, run_id=NULL) ─▶ counters ×N ─▶ usage_daily ─▶ runs_daily ─▶ wallet
  AFTER   lines(run_id)                          ─▶ [usage_daily + run_count · counters · wallet]
```
Bloat: a discriminator with one value carried on three tables, in two unique keys and as a bind in
every ledger statement (`insert_lines.sql:8`, `commit_report.sql:116`, `renew_batch.sql:140`,
`aggregates.sql:11,22`, `afd_fleet_ops/src/sql/select_runner_run_page.sql:41`); a typed id column
beside it that all three writers leave NULL (`commit_report.sql:117`, `renew_batch.sql:141`,
`insert_lines.sql:3-7`) while the charges page selects it
(`afd_billing/src/sql/select_tenant_charges_first.sql:1`); a second rollup whose key is a prefix of
the first's.
Saving: 0 round trips. N + 4 → 4 trigger statements per metering insert; −1 table; −1 TEXT column
on every line and on both rollup keys, so the ledger's unique index, the largest in this area, loses
a text key column; the report scans one table.
FK check: none before or after; money keeps opaque ids (`billing_usage_lines.sql:2-3`), which
SQL-ERASE asks for (`sql.md:171-172`).
UUIDv7: `usage_lines.run_id` becomes the real, always-filled run id; `work_id` goes. Adheres after.
Why safe / risk: medium. Invariants: (1) a run opens in exactly one `(day, fleet, model)` cell,
because every line of a run takes provider and model from the run row (`commit_report.sql:116-117`,
`renew_batch.sql:140-141`), so summing `run_count` over cells gives what `runs_daily` holds;
(2) the opening-slice test keeps its `NOT EXISTS` probe (`billing_runs_daily.sql:32-35`) inside the
daily upsert; (3) sums commute, so one grouped counter upsert equals N. unverified: that
`afd_billing::ledger::log_lines` is only ever called with the run's own model; the `Settlement`
constructors settle it. The report's work-type filter (`aggregates.sql:11,22`) goes with the column;
if it is a public query parameter the docs repository needs its branch.
Test: the statement counter does not see trigger statements, so prove by result in the billing
integration suite: five lines for two runs on one day leave one `usage_daily` row per model with
`run_count` summing to 2, the wallet debited once by the sum, and `pg_stat_get_tuples_updated` on
`fleet.activity_counters` up by 1. Plus a `Window` around the report: `Ran::calls_containing("billing.runs_daily") == 0`.
Sign-off: ☐ yes ☐ no

### FS3. A gate names its grant by id; the grant's keys stop being join keys inside JSON
Path and frequency: per access request and per answer to an access card
BEFORE  (schema `afd_db/schema/20261108122600_fleet_approval_gates.sql:10,27-35`; statements `afd_approval/src/sql/resolve_gate.sql:23-39,61-74`, `afd_approval/src/grant_sql/request_grant.sql:10-19,60-76`)
```
  Shape
    approval_gates.active_grant_id ─▶ integration_grants.id, only while the card is open:
        cleared on resolve (resolve_gate.sql:43), guarded by a CHECK (:29-30), full unique index (:35)
    approval_gates.evidence = {"service": …, "kind": …, "scope": …}: the grant's own natural key
        (uq_integration_grants_fleet_kind_service), copied as JSON text (request/mod.rs:160-164)

  #  statement file              how the gate finds its grant                                   RT
  1  sql/resolve_gate            lock:   g.service = ag.evidence->>'service'                     1
                                         AND g.grant_type = ag.evidence->>'kind'   (:32-33)
                                 update: same two JSON predicates again            (:71-72)
  2  grant_sql/request_grant     open card by active_grant_id (:19); this turn's answered card   1
                                 by evidence->>'service' and evidence->>'kind'     (:69-70)
  Σ  2 statements · 2 round trips · 6 JSON-text predicates standing in for an FK
```
AFTER
```
  Shape
    approval_gates.grant_id UUID NULL ─▶ integration_grants.id ON DELETE CASCADE, set once, kept
    UNIQUE (grant_id) WHERE resolved_at IS NULL: one open card per grant
    active_grant_id, its CHECK and its full unique index gone; evidence stays as what the card shows

  1  sql/resolve_gate            lock and update the grant by g.id = gate.grant_id               1
  2  grant_sql/request_grant     open card: grant_id = $grant AND resolved_at IS NULL;           1
                                 this turn's answered card: grant_id = $grant AND turn_id = $turn
  Σ  2 statements · 2 round trips · 0 JSON predicates
```
```
ASCII flow
  BEFORE  gate ──(fleet_id, evidence->>'service', evidence->>'kind')──▶ grant      text match, twice per answer
          gate ──active_grant_id──▶ grant                                          only while open
  AFTER   gate ──grant_id──▶ grant                                                 always
```
Bloat: one relationship held two ways, neither complete: an FK that is deliberately erased when the
card is answered, and a text copy of the grant's key that every later statement has to parse out of
JSON. The full unique index also carries an entry for every question gate and every answered card,
all NULL.
Saving: 0 round trips. Six JSON predicates become two id predicates; one CHECK and the nulling write
go; the unique index shrinks to open access cards. With F12 (`run_id`, `call_number` typed), no
statement reads a key out of `evidence`.
FK check: `grant_id` → `integration_grants(id)`, CASCADE, replaces the NO ACTION `active_grant_id`;
both rows already die with the fleet (`*_connector_integration_grants.sql:11`). Add the missing
`turn_id` FK or its stated reason here (section 3).
UUIDv7: `approval_gates.id`, `.action_id`, `.grant_id` adhere; the grant id is minted at
`afd_approval/src/request/mod.rs:291-292`.
Why safe / risk: medium, for one reason the schema already names: a partial index on this column once
made the open-card join walk every open card (`fleet_approval_gates.sql:33-34`). The lookup must
spell `resolved_at IS NULL` beside `grant_id = …` so the planner can prove the predicate; an
`EXPLAIN` assertion belongs in the test. The lock order grant → gate
(`resolve_gate.sql:24-27`) is unchanged.
Test: `afd_approval` integration cases: an answered card keeps its `grant_id`; a second request on
the same grant raises a new card; `Window` around resolve with `Ran::total() == 1`; an `EXPLAIN` of
the open-card lookup showing an index scan on the partial unique.
Sign-off: ☐ yes ☐ no

### FS4. One scope rule: every row under a fleet carries `(fleet_id, workspace_id)` and one FK
Path and frequency: every handler that reads or writes a fleet's child rows for a workspace: schedule, trigger, gate, grant, memory and task lists
BEFORE  (schema files named per row; probes `afd_cron/src/sql/fleet_in_workspace.sql`, `afd_approval/src/grant_sql/select_fleet_in_workspace.sql`, `afd_fleet/src/durable_task/sql/read_scope.sql`)
```
  Shape — five ways to say "this row is in that workspace"
    durable_tasks        (fleet_id, workspace_id, tenant_id) composite FK to fleets        proved
    durable_task_inputs  composite FK to tasks                                             proved
    durable_task_items   fleet FK, workspace_id beside it                                  copy, unproved
    triggers             fleet FK, workspace_id beside it (every delivery route filters it) copy, unproved
    approval_gates       fleet FK and a separate workspace FK                              two paths, unlinked
    memory.entries       fleet FK and a separate workspace FK                              two paths, unlinked
    schedules            fleet FK only                                                     no workspace at all
    fleets               UNIQUE (id, workspace_id, tenant_id) only (fleet_fleets.sql:27)

  #  statement                                   why it exists                                  RT
  1  grant_sql/select_fleet_in_workspace         fleet absent, or just no grants? (grant.rs:138-141)   1
  2  grant_sql/select_fleet_grants                                                                    1
  3  durable_task/sql/read_scope                 same question for task lists (fetch.rs:35-45)        1
  4  durable_task/sql/list                                                                            1
  5  afd_cron/sql/fleet_in_workspace             same, at create.rs:144, admit.rs:30, owner.rs:24,    1 each
                                                 release.rs:25
  Σ  2 statements per list where 1 would do · the probe is written three times in three crates
```
AFTER
```
  Shape — one way
    fleets               adds UNIQUE (id, workspace_id)
    every child above    workspace_id NOT NULL and
                         FOREIGN KEY (fleet_id, workspace_id) REFERENCES fleet.fleets (id, workspace_id)
                         ON DELETE CASCADE, in place of its single-column fleet FK
    approval_gates, memory.entries: the separate workspace FK goes; schedules gains workspace_id
    durable_task_effects and billing stay opaque, by design

  1  one list statement, starting from the fleet row:
       FROM fleet.fleets f LEFT JOIN <child> c ON c.fleet_id = f.id
       WHERE f.id = $1 AND f.workspace_id = $2
     no row = the fleet is absent; a row with a NULL child = an empty list                      1
  Σ  1 statement per list · the probe statements deleted
```
```
ASCII flow
  BEFORE  "is the fleet in this workspace?" ─▶ "now read its rows"       two statements, two snapshots
  AFTER   "the fleet in this workspace, with its rows"                    one statement, one snapshot
```
Bloat: a workspace copy that nothing proves on the rows that route deliveries
(`20261124191105_fleet_triggers.sql`), a table with no workspace at all so each of its handlers
proves the fleet first, and two cascade paths into gates and memory, one of which scans
(`memory.entries` indexes `workspace_id` only `WHERE workspace_visible`).
Saving: −1 round trip per grant page, per task list and per schedule list or single read that probes
first. Verified call sites: `afd_approval/src/grant.rs:138-149`,
`afd_fleet/src/durable_task/fetch.rs:35-49`, `afd_cron/src/store/create.rs:144` and
`store/admit.rs:30` (F13). unverified: which schedule handlers call `holds_fleet`
(`afd_cron/src/store/owner.rs:22`) before a list; `grep -rn "holds_fleet" afd_api_*/src` settles it.
FK check: adds the two FKs section 3 reports missing in spirit (`triggers.workspace_id`, items'
workspace) and removes two redundant ones. Each composite FK takes the same key-share lock on the
same fleet row the single-column FK takes today, so no lock order changes.
UUIDv7: only `fleet_id` and `workspace_id` copies, all `UUID`; adheres.
Why safe / risk: medium by width. The invariant is that a fleet never changes workspace: no
`UPDATE fleet.fleets` under `rustd/crates` sets `workspace_id` (grep; the only matches are `WHERE`
predicates at `afd_memory/src/sql/update_access.sql:5` and
`afd_fleet_lifecycle/src/creation/sql/update.sql:7`). Lists stay one snapshot instead of two, which removes a small race (fleet deleted
between probe and read).
Test: per crate, a `Window` around a list for a fleet in another workspace: `Ran::total() == 1` and
the answer is "absent"; a schema case asserting every table in schema `fleet` with a `fleet_id`
column has a composite FK to `fleet.fleets (id, workspace_id)` or a stated exception.
Sign-off: ☐ yes ☐ no

### FS5. Keys stored twice, and a trigger doing an FK's job
Path and frequency: per fleet create (thread insert); per run statement that addresses a thread; per catalogue edit that selects a decision revision
BEFORE  (schema `afd_db/schema/20261108123650_thread_threads.sql:6-21`, `20261108121150_model_decision_revisions.sql:26-60`)
```
  Shape
    thread.threads: id PRIMARY KEY, fleet_id REFERENCES fleets, CHECK (id = fleet_id) (:16),
        and idx_threads_fleet_id only to serve the cascade (:19-21)
    model.platform_models.decision_revision_id ─▶ decision_revisions(id), deferred, plus a SECURITY
        DEFINER constraint trigger that re-reads the row and checks the revision is this model's (:28-55)

  #  statement file                              spells the thread's key as                     RT
  1  creation/sql/insert (:17-19)                SELECT id, id — one value into two columns      1
  2  run/sql/shared/assign_thread (:15)          $1::uuid, $1::uuid                              1
  3  run/sql/shared/lock_cancelled (:3)          s.id = l.fleet_id                               1
  4  run/sql/meter_run (:6)                      l.fleet_id = s.fleet_id                         1
  Σ  2 columns and 2 indexes for one key · 1 definer function and 1 constraint trigger for one FK
```
AFTER
```
  Shape
    thread.threads: id UUID PRIMARY KEY REFERENCES fleet.fleets(id) ON DELETE CASCADE
        fleet_id, the CHECK and idx_threads_fleet_id gone
    model.platform_models: FOREIGN KEY (decision_revision_id, id)
        REFERENCES model.decision_revisions (id, platform_model_id) DEFERRABLE INITIALLY DEFERRED,
        on the existing uq_decision_revisions_id_model (:11); function and trigger gone

  1–4  the same statements, each spelling the key s.id                                           same RT
  Σ  1 column and 1 index for the key · 0 triggers
```
```
ASCII flow
  BEFORE  fleets.id ─▶ threads.fleet_id ══CHECK══ threads.id            decision pointer ─▶ FK + trigger
  AFTER   fleets.id ─▶ threads.id                                        decision pointer ─▶ composite FK
```
Bloat: a constraint whose only job is to keep two columns equal, an index whose only job is to serve
the FK on the second copy, and two spellings of the join in the run statements. On the model side, a
hand-written ownership check beside the declarative one the schema already has the unique key for.
Saving: 0 round trips. −1 index entry per thread insert; −1 column on a row every renewal rewrites;
about 30 lines of trigger schema.
FK check: `threads.id` → `fleets(id)` CASCADE, served by the PK. The composite decision FK still
closes a cycle, so it stays deferred and in the later file, which the SQL rules allow.
UUIDv7: `threads.id` is the fleet's id, minted at `afd_fleet_lifecycle/src/creation/mod.rs:74-76`;
adheres. `thread.threads` belongs to the thread reviewer; it is raised here because fleet create
writes it.
Why safe / risk: low for threads: the CHECK already proves the two columns are one value. Medium for
the model FK. The trigger's comment says it "stands in for a foreign key's lock without granting
UPDATE on immutable revisions" (`:26-27`). unverified: that a plain FK check needs no grant from the
writing role; a test database with `api_runtime` setting the pointer settles it before the trigger goes.
Test: fleet create case unchanged plus a schema assertion that `thread.threads` has no `fleet_id`;
an `afd_admin` integration case that selecting another model's revision fails with a foreign-key
violation and selecting its own succeeds as `api_runtime`.
Sign-off: ☐ yes ☐ no

Considered and not proposed:

- **Splitting `fleet.durable_tasks` into a definition row and a state row.** The row mixes the goal,
  the state machine, budgets, cursors, the wait and the checkpoint pointer, and 12 lines lock it
  (`grep -rn LOCK_DURABLE_TASK afd_fleet/src/durable_task`, constants and tests excluded).
  One row is also what lets a transition be one statement (F3) under one lock. A split saves no round
  trip and adds a join to every read. Revisit only with write-volume numbers from a live system.
- **Moving the six `durable_task_*` columns off `thread.runs`**
  (`afd_db/schema/*_thread_runs.sql:31-41`) into a task-owned side table. It would put task state in
  the task schema, but `meter_run.sql:13-14` and `sql/run.sql:3` read them with the run on every
  renewal and guard, so each would gain a join. Leave.
- **Folding `fleet.activity_counters` into `fleet.fleets`.** The counter row is rewritten on every
  turn and every metering insert; on the fleet row that would contend with the fleet lock memory
  capture takes (`afd_fleet/src/run/fence/lock_memory_fleet.sql`). Leave.

### Statement trims (F1–F16)

### F1. Task run issue and every lock + read pair: lock inside the statement
Path and frequency: per issue of a run whose head turn belongs to a task; the pair also runs on every task call that loads its execution
BEFORE  (`afd_fleet/src/run/issue/mod.rs:98-145`, `afd_fleet/src/durable_task/run.rs:43-113`)
```
  #  statement file                       touches                          lock                 RT
  0  BEGIN (issue/mod.rs:98)                                                                    1
  1  durable_task/sql/lock_issue_scope    workspace, fleet, thread         key share, thread    1
  2  lock_host (issue/mod.rs:102)         runner capacity row              row                  1
  3  decision freeze (issue/mod.rs:112)   thread.runs snapshot             —                  0–1
  4  run/sql/insert_run_with_turn         thread.runs, thread.turns        new rows             1
  5  durable_task/sql/issue_source        turn, fleet, runner, task        —                    1
  6  durable_task/sql/lock_durable_task   fleet.durable_tasks              FOR UPDATE           1   <- answer discarded (run.rs:87)
  7  durable_task/sql/issue_run           durable_tasks, runs, threads     same row again       1
  8  durable_task/sql/read                durable_tasks, checkpoint, effect —                   1   <- re-reads the row #7 wrote
  9  COMMIT (issue/mod.rs:145)                                                                  1
  Σ  7–8 statements · 9–10 round trips · 1 task row locked, then written, then read
```
AFTER
```
  0–5  unchanged
  6    durable_task/sql/issue_run         held AS MATERIALIZED (… FOR UPDATE)      FOR UPDATE   1
                                          instant AS MATERIALIZED (clock FROM held)
                                          UPDATE … RETURNING the snapshot columns,
                                          joined to checkpoint and latest effect
  7    COMMIT                                                                                   1
  Σ  5–6 statements · 7–8 round trips · 1 task row locked and written once
```
The same pair elsewhere becomes one statement, `read.sql` with `FOR UPDATE OF t` appended:
`durable_task/execution.rs:59` + `:67`, `durable_task/control.rs:83` + `:91`,
`durable_task/statements.rs:46` + `:54`.
```
ASCII flow
  BEFORE  issue ─▶ source ─▶ LOCK task ─▶ UPDATE task ─▶ READ task ─▶ commit
                             (answer dropped)  (same row)    (same row)
  AFTER   issue ─▶ source ─▶ [lock → clock → UPDATE → RETURNING snapshot] ─▶ commit
```
Bloat: a lock statement whose answer is thrown away (`run.rs:87` binds `_locked`), kept only because
`issue_run.sql` reads the clock before it has the row; then a read of the row the statement before it
just wrote.
Saving: −2 round trips per task run issue; −1 per `execution::load`, control and statements call.
FK check: `fk_durable_tasks_fleet_scope`, `fk_durable_tasks_item` — valid, untouched.
UUIDv7: `durable_tasks.id`, `thread.runs.id` — adhere, bound as `Uuid7`.
Why safe / risk: low for the lock fold, medium for the read fold. The invariant is SQL-LOCKCLOCK:
lock the row, then read the clock in a MATERIALIZED step that depends on it, the shape
`run/sql/meter_run.sql:4-27` already uses. A data-modifying CTE cannot see its own write, so the
snapshot comes from `RETURNING`, never from a second scan. The read fold copies `read.sql`'s
projection; build it from the one file so the two cannot drift.
Test: new `integration_durable_tasks` case: open a `Window` from
`rustd/crates/daemon/afd_db/src/test_util/statements.rs`, issue a task-bound run, assert
`Ran::calls_containing("FROM fleet.durable_tasks") == 2` (source read and the folded statement) and
that the snapshot equals a fresh `read.sql`.
Sign-off: ☐ yes ☐ no

### F2. Task guard: four statements become two
Path and frequency: per guarded task call — every task tool call, report prepare, effect reserve, input receipt; three times inside one input acceptance
BEFORE  (`afd_fleet/src/durable_task/guard.rs:77-120`)
```
  #  statement file                 touches                           lock                    RT
  1  sql/run_scope                  thread.runs                       —                       1
  2  sql/lock_scope                 identity.workspaces, fleet.fleets key share ×2            1
  3  sql/lock_thread                thread.threads ⋈ thread.runs      NO KEY UPDATE           1
  4  sql/run                        runs ⋈ runner ⋈ thread ⋈ fleet,   NO KEY UPDATE (run)     1
                                    recursive turns, person check
  Σ  4 statements · 4 round trips · 4 row locks
```
AFTER
```
  1  sql/guard_locks (new)          scope AS MATERIALIZED (run_scope, no lock)                1
                                    → workspace (identity.lock_workspace) → fleet KEY SHARE
                                    → thread NO KEY UPDATE, each a MATERIALIZED CTE in that order
  2  sql/run (unchanged)            as today, on a snapshot taken after the locks             1
  Σ  2 statements · 2 round trips · 4 row locks, same order
```
`guard::scope` (`guard.rs:122-130`, `lock_scope` + `lock_scope_thread`) folds the same way: 2 → 1.
```
ASCII flow
  BEFORE  scope? ─▶ lock ws+fleet ─▶ lock thread ─▶ read+lock run
            RT        RT               RT             RT
  AFTER   [scope → ws → fleet → thread]  ─▶  read+lock run
                     RT                          RT
```
Bloat: three round trips that only carry two ids from one statement to the next.
Saving: −2 round trips per guard; −1 per `guard::scope`.
FK check: none touched.
UUIDv7: `thread.runs.id`, `fleet_id`, `workspace_id` — adhere.
Why safe / risk: medium. Two invariants. (1) Lock order workspace → fleet → thread → run is kept by
chaining MATERIALIZED CTEs, which `durable_task/decision/sql/issue.sql:26-47` already relies on.
(2) The comment at `guard.rs:99-100` says the deadline and fence are checked with the thread and
parent locks already held. That is why `run.sql` must stay its own statement: one statement shares
one snapshot, so a 4 → 1 fold would check a pre-wait fence and a pre-wait person check. The scope
read stays first and unlocked, as `guard.rs:83-84` requires for fleet deletion.
Test: new `integration_durable_tasks` case counting `Ran::total() == 2` for one guard, plus the
existing fleet-delete-versus-guard deadlock case rerun unchanged.
Sign-off: ☐ yes ☐ no

### F3. Task settle: one transition statement instead of three or four
Path and frequency: per task settle that changes state (a run's report finishing, blocking, waiting or continuing)
BEFORE  (`afd_fleet/src/durable_task/report/settle.rs:274-296`, arm at `settle.rs:127`)
```
  #  statement file                  touches                     lock                 RT
  1  waits/sql/cancel                fleet.durable_tasks         row (held)           1
  2  waits/sql/transition            fleet.durable_tasks         same row             1
  3  sql/retire_continuations        thread.turns ⋈ task         turn rows            1
  4  waits/sql/arm (Waiting only)    fleet.durable_tasks         same row             1
  Σ  3–4 statements · 3–4 round trips · 2–3 new versions of one task row
```
AFTER
```
  1  waits/sql/transition            WITH moved AS (UPDATE fleet.durable_tasks SET status, generation + 1,
                                       stop_generation + 1, resource_version + 1, terminal_at,
                                       checkpoint_cleanup_at, the wait cancelled or re-armed
                                     RETURNING id, fleet_id, workspace_id, generation)
                                     UPDATE thread.turns … FROM moved                    1
  Σ  1 statement · 1 round trip · 1 new version of the task row
```
```
ASCII flow
  BEFORE  cancel wait ─▶ move state ─▶ retire turns ─▶ (arm wait)      task row: v1→v2→v3→(v4)
  AFTER   [move state + wait + retire turns]                           task row: v1→v2
```
Bloat: the same row updated two or three times in a row; each version also writes the partial
indexes whose columns move (`20261108125000_fleet_durable_tasks.sql:65,73-75,77`).
Saving: −2 round trips per settle, −3 when the task waits; −1 or −2 row versions.
FK check: none touched; `thread.turns.durable_task_id` belongs to the thread reviewer.
UUIDv7: `durable_tasks.id` — adheres.
Why safe / risk: low. The task row is already held `FOR UPDATE` by `report/row.sql` (`settle.rs:42`),
so the clock is read after the lock. `retire_continuations.sql:5` compares against the task's
generation **after** the bump; inside one statement that value must come from `RETURNING`, not from
a join to the table. `arm.sql:6` refuses a live wait; cancel-then-arm in one `SET` gives the same
end state.
Test: extend the settle cases in `integration_durable_tasks`: `Ran::calls_containing("UPDATE fleet.durable_tasks") == 1`
across a settle, and the retired-continuation assertions unchanged.
Sign-off: ☐ yes ☐ no

### F4. Per-run renewal of a task run: use the price-book cache, let `usage_record` lock its own row
Path and frequency: per renewal tick of a run bound to a task (plain runs renew in the host batch, `afd_fleet/src/run/renew/batch/mod.rs:11-14`); the last two rows also run per task run report
BEFORE  (`afd_fleet/src/run/renew/mod.rs:176-222`, `renew/extend.rs:56-100`, `run/usage/slice.rs:75-86`, `durable_task/usage.rs:22-57`), platform posture, one measured slice
```
  #   statement file                         touches                      lock               RT
  1   run/sql/select_run_for_renew           thread.runs                  —                  1
  2   afd_billing/sql/select_price_book      model.* (rates.rs:143)       —                  1
  3   afd_billing/sql/select_wallet          billing.wallets              —                  1
  4   afd_billing/sql/select_price_book      model.* (usage/mod.rs:56-71) —                  1   <- same book again
  5   BEGIN                                                                                  1
  6   lock_host_capacity (extend.rs:57)      runner capacity              row                1
  7   run/sql/shared/lock_cancelled          thread, run                  NO KEY UPDATE ×2   1
  8   run/sql/meter_run                      thread, run, task, turn      same 2 + task      1
                                                                          FOR UPDATE
  9   afd_billing/ledger/sql/insert_lines    billing.usage_lines          + 4 triggers       1
  10  durable_task/sql/usage_owner           thread.runs                  —                  1   <- #8 read this
  11  durable_task/sql/lock_durable_task     fleet.durable_tasks          FOR UPDATE         1   <- #8 holds this
  12  durable_task/sql/usage_record          runs, durable_tasks          rows               1
  13  COMMIT                                                                                 1
  Σ  11 statements · 13 round trips · task row locked twice, price book read twice
```
AFTER
```
  1   run/sql/select_run_for_renew           + (SELECT number FROM model.revision) AS catalogue_version   1
      price book from `Runs::prices()` by that version (0 statements warm), estimate via
      `Accounts::estimate_from`
  2   afd_billing/sql/select_wallet                                                          1
  3   BEGIN                                                                                  1
  4   lock_host_capacity                                                                     1
  5   run/sql/shared/lock_cancelled                                                          1
  6   run/sql/meter_run                                                                      1
  7   afd_billing/ledger/sql/insert_lines                                                    1
  8   durable_task/sql/usage_record          measured → held (FOR UPDATE OF t) → clock → UPDATE;        1
                                             no row for a run with no task
  9   COMMIT                                                                                 1
  Σ  7 statements · 9 round trips
```
```
ASCII flow
  BEFORE  run? ─ book ─ wallet ─ book ─┬─ lock ─ meter ─ lines ─ owner? ─ LOCK task ─ record ─┐
  AFTER   run?+version ─ wallet ───────┴─ lock ─ meter ─ lines ─ [lock task → record] ────────┘
          (book: cache hit)
```
Bloat: the batch path already prices from a version-keyed cache
(`run/renew/batch/pricing.rs:67-77`, version from `run/sql/select_renewals.sql:11-12`); the per-run
path bypasses it twice (`afd_billing/src/rates.rs:125-143` and `run/usage/mod.rs:56-71`).
`usage_owner.sql` re-reads the `durable_task_id` that `meter_run.sql:13` just read, and
`lock_durable_task.sql` re-locks the row `meter_run.sql:19-25` holds in the same transaction.
Saving: −4 round trips per task-run renewal; −2 per task run report (`run/commit/mod.rs:252-253`
calls the same three statements).
FK check: none; `usage_lines` has none by design.
UUIDv7: `usage_lines.id` minted at `afd_billing/src/ledger/lines.rs:41-45` — adheres.
Why safe / risk: low. A book is keyed by `(posture, provider, model, catalogue_version)` and the
version is read in the same statement as the run, so a price change is a new key, never a stale
book. `usage_record.sql` taking its own `FOR UPDATE` before its clock read satisfies SQL-LOCKCLOCK
whether or not the caller already holds the row. Folding `lock_cancelled` into `meter_run` would
save one more but changes what a cancelled run meters (`extend.rs:69-78`): medium, left out.
Test: new `integration_*` case in the renewal suite: `Window` around one per-run renewal of a task
run, `Ran::calls_containing("model.platform_model_prices") == 0` on a warm cache and
`Ran::calls_containing("FROM fleet.durable_tasks") == 1`, beside the existing metering assertions
(line count, wallet debit).
Sign-off: ☐ yes ☐ no

### F5. Task input acceptance: one preflight, no repeated scope read, no read-back
Path and frequency: per accepted task input batch (a person's steer or a new task from a turn); counted for one steer of a running task by a run not bound to it
BEFORE  (`afd_fleet/src/durable_task/bindings/mod.rs:20-66`, `accept/mod.rs:56-137`, `accept/commit.rs:21-68`, `accept/input.rs:77-148`)
```
  #      statement                               touches                    lock              RT
  A  existing (accept/mod.rs:101-113)
  0      BEGIN                                                                                1
  1–4    guard::replay_run (4 statements)        scope, thread, run         share             4
  5      accept replay read                      items, inputs              —                 1
  6      COMMIT                                                                               1
  B  source (bindings/mod.rs:50-66)
  7      BEGIN                                                                                1
  8–11   guard::run (4)                          scope, thread, run         NO KEY UPDATE     4
  12     accept source lock                      thread.turns               row               1
  13     COMMIT                                                                               1
  C  bind pre-reads (accept/mod.rs:61, accept/input.rs:37-43)
  14     sql/run_scope                           thread.runs                —                 1   <- 4th time
  15     accept/sql/input_origin                 task, origin               —                 1
  D  commit (accept/commit.rs:29-57)
  16     BEGIN                                                                                1
  17–20  guard::run (4)                          scope, thread, run         NO KEY UPDATE     4
  21     accept source lock                      thread.turns               row               1
  22     accept replay read                      items, inputs              —                 1
  23     accept/sql/plan                         thread.turns               row               1
  24     sql/insert_item                         durable_task_items         new row           1
  25     sql/lock_durable_task                   durable_tasks              FOR UPDATE        1
  26     accept/sql/input_cursor                 durable_tasks              same row          1
  27     accept/sql/input                        durable_task_inputs        new row, 5 indexes 1
  28     run/sql/execution_deadline              thread.runs                —                 1
  29     COMMIT                                                                               1
  E  announce (accept/mod.rs:115-137)
  30     sql/read (per bound item)               durable_tasks …            —                 1   <- only for resource_version
  Σ  25 statements · 31 round trips · 3 transactions · the guard 3 times, `run_scope.sql` 4 times
```
unverified: `tasks.turns.prepare` (`accept/mod.rs:96`) and the scope probe inside `read::read`
(`fetch.rs:35-45`) are not counted; reading `afd_turns` prepare and `read.rs:12-28` settles each.
AFTER
```
  A+B  one preflight under the replay (share) locks
  0      BEGIN                                                                                1
  1–4    guard::replay_run                                                                    4
  5      accept replay read                                                                   1
  6      accept source read (share)              only on a miss                               1
  7      COMMIT                                                                               1
  C
  8      accept/sql/input_origin                 scope taken from the guard's row             1
  D
  9      BEGIN                                                                                1
  10–13  guard::run                                                                           4
  14     accept source lock                                                                   1
  15     accept replay read                                                                   1
  16     accept/sql/plan                                                                      1
  17     sql/insert_item                                                                      1
  18     sql/lock_durable_task                                                                1
  19     accept/sql/input_cursor + input         UPDATE … RETURNING → INSERT, one statement,  1
                                                 also RETURNING resource_version
  20     run/sql/execution_deadline                                                           1
  21     COMMIT                                                                               1
  E      announce from the returned resource_version                                          0
  Σ  18 statements · 22 round trips · 2 transactions
```
```
ASCII flow
  BEFORE  [guard·replay] ─ [guard·source] ─ scope? ─ origin ─ [guard·source·replay·plan·item·lock·cursor·input·deadline] ─ read
  AFTER   [guard·replay·source]           ─────────  origin ─ [guard·source·replay·plan·item·lock·cursor+input·deadline]
```
Bloat: two preflight transactions that prove the same run; a scope read whose answer three guards
already returned (`RunRow` carries `fleet_id` and `workspace_id`, `sql/run.sql:27`); a full task read
after commit for one integer.
Saving: −9 round trips per acceptance (31 → 22). With F2 on the two remaining guards: 18.
FK check: inputs → tasks and inputs → items — valid; F15 removes the second one's column.
UUIDv7: item id `accept/prepare.rs:24`, task id `accept/prepare.rs:28` — adhere.
Why safe / risk: medium. The preflight only decides "replay or go on" and reads the message; the
commit re-locks and re-checks the source under the exclusive guard (`accept/commit.rs:32-41`), so a
share-locked preflight read cannot admit anything the commit would refuse. The comment at
`guard.rs:63-64` (a replay transaction ends before any mutation) still holds: the preflight commits
before the remote target reads. Cursor and insert in one statement keep `sequence` from `RETURNING`.
Test: new `integration_durable_tasks` case: `Window` around one steer, `Ran::total() == 18`,
`transactions_begun == 2`, `Ran::calls_containing("FROM thread.runs\nWHERE id = $1 AND runner_id = $2") == 3`.
Sign-off: ☐ yes ☐ no

### F6. Input receipt: return what was written instead of re-reading it
Path and frequency: per task input receipt applied by a run
BEFORE  (`afd_fleet/src/durable_task/input_receipt/mod.rs:13-98`), apply-here arm
```
  #     statement file                    touches                 lock               RT
  0     BEGIN                                                                        1
  1–4   guard::run                        scope, thread, run      NO KEY UPDATE      4
  5     input_receipt/sql/item (:32)      durable_task_items      —                  1
  6     input_receipt/sql/replay (:33)    items                   —                  1
  7     sql/lock_durable_task (:116)      durable_tasks           FOR UPDATE         1
  8     sql/read                          durable_tasks …         —                  1
  9     input_receipt/sql/apply (:118)    durable_tasks           same row           1
  10    input_receipt/sql/applied (:51)   durable_task_items      row                1
  11    input_receipt/sql/item (:76)      items ⋈ tasks ⋈ inputs  —                  1   <- columns #9 just wrote
  12    COMMIT                                                                       1
  13    sql/read (:91)                    durable_tasks …         —                  1   <- for resource_version
  Σ  12 statements · 14 round trips
```
AFTER
```
  5–10 as today, with `apply.sql` RETURNING generation, title, status, covered_input_sequence and
       resource_version: everything #11 and #13 read that #9 changed
  Σ  10 statements · 12 round trips   (9 / 11 with F1's lock + read pair, 7 / 9 with F2 too)
```
```
ASCII flow
  BEFORE  guard ─ item ─ replay ─ lock ─ read ─ apply ─ applied ─ item ─ commit ─ read
  AFTER   guard ─ item ─ replay ─ lock ─ read ─ apply⟲ ─ applied⟲ ─ commit
```
Bloat: the item, task and input join (`input_receipt/sql/item.sql:1-7`) run a second time to see
the task columns the apply statement just wrote, and a post-commit task read for one integer.
Saving: −2 round trips per receipt.
FK check: none touched.
UUIDv7: `durable_task_items.operation_id` — adheres by shape; the SQL-RETRYKEY note in section 2 applies here.
Why safe / risk: low. `RETURNING` reads the row version the statement wrote, which is what the
second `item.sql` reads back. Today `apply.sql:1-3` returns nothing and `applied.sql:4` returns only
`id`; the item's own columns and the input's `sequence` do not change between the two reads.
Test: `integration_durable_tasks` receipt case with a `Window`: `Ran::calls_containing("fleet.durable_task_items") == 3`.
Sign-off: ☐ yes ☐ no

### F7. Memory load: one statement through a definer function
Path and frequency: per run delivery (`afd_fleet/src/run/deliver/window.rs:32`) and per runner memory load (`afd_fleet/src/run/memory.rs:66-85`)
BEFORE  (`afd_memory/src/postgres/mod.rs:80-100`, `afd_memory/src/postgres/read.rs:39-53`, `afd_memory/src/load.rs:43-98`)
```
  #  statement                              touches                  lock        RT
  0  BEGIN (mod.rs:87)                                                           1
  1  SET LOCAL ROLE memory_runtime                                               1
  2  select all for fleet                   memory.entries           —           1
  3  select shared in workspace (if reads)  memory.entries           —         0–1
  4  COMMIT (mod.rs:96)                                                          1
  5  sql/select_fleet_names (access.rs:175-184) fleet.fleets         —         0–1   other fleets' entries only
  Σ  2–4 statements + role switch · 5–7 round trips · 0 locks
```
AFTER
```
  1  SELECT … FROM memory.window($fleet, $reads_workspace, …)   SECURITY DEFINER, STABLE,     1
     search_path pinned, EXECUTE granted to api_runtime only
  2  sql/select_fleet_names                                                                 0–1
  Σ  1–2 statements · 1–2 round trips
```
```
ASCII flow
  BEFORE  BEGIN ─ SET ROLE ─ own ─ shared ─ COMMIT ─ names
  AFTER   memory.window() ─ names
```
Bloat: a transaction and a role switch wrapped around one or two plain reads.
Saving: −4 round trips per memory load.
FK check: `memory.entries.fleet_id`, `.workspace_id` — valid, untouched.
UUIDv7: `memory.entries.id` — adheres.
Why safe / risk: medium, and it is the owner's call because it moves a privilege boundary. Today
`api_runtime` reaches the table by switching role; after, it reaches it through one function whose
body is the two reads. The precedent is `identity.lock_workspace`
(`afd_db/schema/20261108120300_identity_workspaces.sql:31-39`): definer, pinned `search_path`,
`REVOKE ALL … FROM PUBLIC`, one `GRANT EXECUTE`. The invariant: the function takes ids and returns
rows; it accepts no SQL text and no column list.
Test: new `integration_*` case in `afd_memory`: `Window` around `load_scoped`, `Ran::total() == 1`,
`transactions_begun == 0`, and a negative test that `api_runtime` still cannot `SELECT` the table.
Sign-off: ☐ yes ☐ no

### F8. Memory save: one upsert for N deltas, one fleet lock
Path and frequency: per runner memory capture of N deltas
BEFORE  (`afd_fleet/src/run/memory.rs:117-213`, `afd_memory/src/memories.rs:157-181`, `afd_memory/src/postgres/write.rs:49-91`)
```
  #        statement                            touches            lock               RT
  1        live fence for run                   thread.*           —                  1
  2        BEGIN (memory.rs:178)                                                      1
  3        run/fence/lock_memory_fleet (:181)   fleet.fleets       NO KEY UPDATE      1
  4        fence holds (:193)                   thread.*           —                  1
  5        afd_memory/sql/lock_capture          fleet.fleets       same row again     1
  6        SET LOCAL ROLE (write.rs:56)                                               1
  7..6+N   afd_memory/sql/upsert_entry × N (write.rs:60-73) memory.entries rows      N
  7+N      delete aged in category (write.rs:75) memory.entries    rows               1
  8+N      restore api role (write.rs:86)                                             1
  9+N      fence holds, recheck (memory.rs:204) thread.*           —                  1
  10+N     COMMIT (memory.rs:210)                                                     1
  Σ  N + 8 statements · N + 10 round trips · the fleet row locked twice
```
AFTER
```
  3   afd_memory/sql/lock_capture      the one fleet lock, taken first; its row passed down      1
  …   upsert_entries                   INSERT … SELECT FROM unnest($ids::uuid[], $keys::text[], …)
                                       ON CONFLICT (fleet_id, key) DO UPDATE                     1
  Σ  8 statements · 10 round trips
```
```
ASCII flow
  BEFORE  lock fleet ─ holds ─ lock fleet ─ SET ─ upsert ─ upsert ─ … ─ sweep ─ RESET ─ holds
  AFTER   lock fleet ─ holds ─────────────  SET ─ upsert[N] ──────────── sweep ─ RESET ─ holds
```
Bloat: an N+1 loop (`write.rs:60`), and two statements that take the same lock on the same row.
Saving: −N round trips per capture (−1 lock, −(N − 1) upserts): 5 deltas go from 15 to 10.
FK check: `memory.entries.fleet_id` → `fleets` — valid; the fleet lock is what holds it.
UUIDv7: ids minted per delta at `write.rs:61` and bound as `uuid[]` — adheres.
Why safe / risk: low. One `ON CONFLICT DO UPDATE` statement may not touch a row twice, so two deltas
with one key must be collapsed to the last before the bind; today the loop makes the last win, so
the result is the same. The aged sweep stays its own statement because it must see the new rows.
Test: `afd_memory` integration case: `Window` around a five-delta capture,
`Ran::calls_containing("INSERT INTO memory.entries") == 1`, plus a duplicate-key batch asserting the
last value stored.
Sign-off: ☐ yes ☐ no

### F9. Fleet read: drop the read-only transaction and the second ownership probe
Path and frequency: per fleet detail read (`GET` of one fleet)
BEFORE  (`afd_fleet_lifecycle/src/creation/read.rs:55-73`, `afd_approval/src/grant.rs:137-150`)
```
  #  statement file                              touches                      lock   RT
  0  BEGIN                                                                           1
  1  person/sql/person_read                      identity.users               —      1
  2  person/sql/member (not the personal owner)  identity.memberships         —    0–1
  3  creation/sql/locked                         fleets, counters, gates      —      1
  4  afd_ingress/trigger/sql/list                fleet.triggers               —      1
  5  COMMIT                                                                          1
  6  grant_sql/select_fleet_in_workspace         fleet.fleets                 —      1   <- #3 proved this
  7  grant_sql/select_fleet_grants               connector.integration_grants —      1
  Σ  5–6 statements · 7–8 round trips · 0 locks
```
AFTER
```
  1–4 as today, no BEGIN / COMMIT; 7 through a grant read that takes the fleet as already proved
  Σ  4–5 statements · 4–5 round trips
```
```
ASCII flow
  BEFORE  BEGIN ─ person ─ member ─ fleet ─ triggers ─ COMMIT ─ fleet again ─ grants
  AFTER           person ─ member ─ fleet ─ triggers ────────────────────────  grants
```
Bloat: a transaction around statements that hold nothing — `locked.sql:1-2` says so itself — and a
second proof that the fleet is in the workspace, 3 statements after the first (`locked.sql:22`).
Saving: −3 round trips per fleet read.
FK check: `fk_fleets_workspace_tenant` — valid, untouched.
UUIDv7: `fleets.id` adheres; `model_ref` is returned as TEXT (`locked.sql:8`), see F11.
Why safe / risk: low. Under READ COMMITTED each statement has its own snapshot inside a transaction
too, so the transaction bought no consistency; the repository says the same at
`afd_fleet/src/durable_task/fetch.rs:32-33`. Fleet create (`creation/create.rs:130-192`) keeps its
transaction and its read-back: that read also carries the counters the first turn's trigger bumped.
Test: `afd_fleet_lifecycle` integration case: `Window` around `Creations::read`,
`transactions_begun == 0`, `Ran::calls_containing("FROM fleet.fleets") == 1`.
Sign-off: ☐ yes ☐ no

### F10. Approval gate resolve: read the fleet counters once
Path and frequency: per gate answer that resumes a waiting run
BEFORE  (`afd_approval/src/inbox/resolve/stood.rs:47-102`, `afd_approval/src/inbox/resolve/mod.rs:151-286`)
```
  #  statement                                touches                              lock                    RT
  1  sql/resolve_gate                         fleets, threads, grants, gates       key share, thread, grant, 1
                                                                                   gate
  2  turns.admit (mod.rs:206-223)             thread reviewer's statements         —                       n
  3  afd_turns INSERT_TURN (mod.rs:266)       thread.turns                         new row                 1
  4  fleet counters (mod.rs:280)              fleet.activity_counters              —                       1
  5  fleet counters (mod.rs:165-166)          fleet.activity_counters              —                       1   <- again
  Σ  4 + n statements · 4 + n round trips
```
AFTER
```
  1–4 as today; the answer announcement reuses the counters #4 read
  Σ  3 + n statements · 3 + n round trips
```
```
ASCII flow
  BEFORE  resolve ─ admit ─ insert turn ─ counters ─ counters ─ announce
  AFTER   resolve ─ admit ─ insert turn ─ counters ──────────── announce
```
Bloat: one read twice, milliseconds apart, on two connections.
Saving: −1 round trip per answered gate. The resolve itself is already one statement and needs nothing.
FK check: gates `fleet_id`, `workspace_id`, `active_grant_id` — valid. `turn_id` has no FK and no
stated reason (section 3).
UUIDv7: `approval_gates.id`, `.action_id` adhere; `evidence.run_id` does not (F12).
Why safe / risk: low. Both reads are best-effort display counters taken after the same insert. A
gate that resumes nothing still reads once, as today. unverified: `n`, the statements inside
`turns.admit`; the thread reviewer's trace settles it.
Test: `afd_approval` integration case: `Window` around `Inbox::resolve`,
`Ran::calls_containing("fleet.activity_counters") == 1`.
Sign-off: ☐ yes ☐ no

### F11. `fleet.fleets.model_ref` TEXT becomes `tenant_model_id UUID`
Path and frequency: per fleet create, per fleet read, per catalogue page, per runtime model resolve
BEFORE  (`afd_fleet_lifecycle/src/creation/model.rs:20-42`)
```
  #  statement file                              touches                 lock   RT
  1  creation/sql/default_model                  model.tenant_models     —      1   SELECT COALESCE(m.id::text, $2::text)
  2  afd_credential catalogue/sql/page           model.tenant_models     —      1   e.id::text AS reference
  3  registered/mod.rs:131-138                   —                       —      0   Uuid7::parse(the text) on every resolve
  Σ  2 statements carry an id ↔ text cast · the same round trips after
```
AFTER
```
  fleet.fleets.tenant_model_id UUID NULL REFERENCES model.tenant_models(id), NULL meaning the
  platform default; statements bind and read `Uuid7`; no cast
  Σ  same statements · same round trips · 0 casts
```
```
ASCII flow
  BEFORE  tenant_models.id (uuid) ─ ::text ─▶ fleets.model_ref (text) ─ parse ─▶ Uuid7
  AFTER   tenant_models.id (uuid) ──────────▶ fleets.tenant_model_id (uuid, FK)
```
Bloat: none in round trips; one identifier stored in two types, and a sentinel word sharing its column.
Saving: 0 round trips. Removes two casts and one parse per resolve.
FK check: adds the FK that cannot exist today. **The `ON DELETE` is the owner's call**: `SET NULL`
quietly moves a fleet to the platform default when its model entry is deleted
(`afd_credential/src/provider/entries/sql/delete_entry.sql:1`); `RESTRICT` refuses the delete while
a fleet uses it. Today a deleted entry leaves the fleet naming nothing. My call: `RESTRICT`.
UUIDv7: the one column in `fleet.fleets` that does not adhere; adheres after.
Why safe / risk: medium. Nothing is in production, so the column is edited in place in
`20261108121900_fleet_fleets.sql:13`; the wire field can keep its spelling. The invariant: NULL is
the only spelling of "platform default", so `PLATFORM_MODEL_REF` leaves the database.
Test: extend `afd_db/tests/integration_uuid_text.rs` with a case that `fleet.fleets` has no TEXT
column holding an identifier, and a fleet-create case with a `Window` asserting no statement text
contains `::text`.
Sign-off: ☐ yes ☐ no

### F12. Approval evidence: `run_id` and `call_number` leave the JSON
FS3 moves the gate's grant link out of the same JSON; the two together leave no key in `evidence`.
Path and frequency: per access request raised by a tool call; read per continuation history load
BEFORE  (`afd_approval/src/request/mod.rs:156-173`)
```
  #  statement file                                    touches                 lock   RT
  1  grant_sql/request_grant                           approval_gates.evidence row    1   {"run_id": "<uuid as text>", "call_number": n}
  2  run/sql/history/select_access_asking_turn (:8-9)  approval_gates          —      1   (g.evidence->>'run_id')::uuid
  Σ  2 statements · 2 round trips · 1 text → uuid cast
```
AFTER
```
  fleet.approval_gates.call_run_id UUID NULL, call_number BIGINT NULL (both or neither);
  request_grant binds them, the history read selects them
  Σ  2 statements · 2 round trips · 0 casts
```
```
ASCII flow
  BEFORE  run id ─ to_string ─▶ evidence JSON ─ ->> ─ ::uuid ─▶ Uuid7
  AFTER   run id ─────────────▶ call_run_id UUID ────────────▶ Uuid7
```
Bloat: none in round trips; a minted id stored as a JSON string.
Saving: 0 round trips; removes the only text → uuid cast in my area.
FK check: no FK on `call_run_id` — a gate outlives the run that raised it
(`20261108122600_fleet_approval_gates.sql:1`); say so in the slot, as SQL-FKNAME asks.
UUIDv7: `evidence.run_id` does not adhere today; adheres after. `evidence.service`, `.kind` and
`.scope` are not identifiers and stay.
Why safe / risk: low. The two keys are written in one place (`request/mod.rs:168-171`) and read in one.
Test: `afd_approval` integration case asserting `evidence ? 'run_id'` is false on a new card and the
history read returns the run id.
Sign-off: ☐ yes ☐ no

### F13. Schedule create: one fleet lock statement, one count
Path and frequency: per schedule create (a person, or a fleet's tool call with a keyed id)
BEFORE  (`afd_cron/src/store/create.rs:49-126`, `afd_cron/src/store/admit.rs:24-66`), keyed create by a fleet
```
  #   statement file                        touches            lock                       RT
  0   BEGIN (create.rs:62)                                                                1
  1   sql/fleet_in_workspace (create.rs:144) fleet.fleets      —                          1
  2   sql/select_one (create.rs:151)        fleet.schedules    —                          1
  3   sql/fleet_in_workspace (admit.rs:30)  fleet.fleets       —                          1   <- same probe
  4   sql/lock_fleet (admit.rs:40)          fleet.fleets       key share + advisory       1
  5   sql/count_for_source (admit.rs:47)    fleet.schedules    —                          1
  6   sql/count_for_fleet (admit.rs:51)     fleet.schedules    —                          1
  7   guard holds (create.rs:84-88)         thread.*           —                          1
  8   sql/insert (create.rs:93)             fleet.schedules    new row                    1
  9   sql/set_fire_at (once only, :114)     fleet.schedules    row                      0–1
  10  activity record (create.rs:123)       thread reviewer's  —                          n
  11  COMMIT                                                                              1
  Σ  8–9 + n statements · 10–11 + n round trips
```
AFTER
```
  3+4  sql/lock_fleet_in_workspace          already exists (store/edit/guard.rs:17)       1
  5+6  one count: count(*), count(*) FILTER (WHERE source = $2)                           1
  1    dropped on the keyed arm: the lock statement answers it first
  Σ  5–6 + n statements · 7–8 + n round trips
```
```
ASCII flow
  BEFORE  in ws? ─ row? ─ in ws? ─ lock ─ count ─ count ─ holds ─ insert
  AFTER   lock+in ws ─ row? ─ counts ─ holds ─ insert
```
Bloat: the workspace probe twice, a lock statement beside a variant that already carries the
predicate, two counts over the same index range.
Saving: −3 round trips per keyed create, −2 per person's create.
FK check: `schedules.fleet_id` → `fleets` — valid; the key share in `lock_fleet.sql:5-10` is the one
the insert's FK takes anyway.
UUIDv7: `schedules.id` adheres (`store/mod.rs:105-106` or the parsed call item).
`provider_schedule_id` is the row's id as text until the scheduler names one (`create.rs:213`): a key, not a cast.
Why safe / risk: low. The counts must still run after the advisory turn is taken (`admit.rs:5-7`);
one statement after the lock keeps that. The caps `MAX_SCHEDULES_PER_FLEET = 32` and its half
(`afd_cron/src/model.rs:28,36`) are untouched; whether 32 is a forced limit is the owner's "no
invented limits" question, not this proposal's.
Test: `afd_cron` integration case: `Window` around a keyed create, `Ran::calls_containing("FROM fleet.fleets") == 1`
and `Ran::calls_containing("count(*)") == 1`.
Sign-off: ☐ yes ☐ no

### F14. Metering insert: one counter write per statement, and drop the column nobody fills
The small first step of FS2; take this alone only if FS2 is declined.
Path and frequency: per metering insert — every renewal with usage and every run report; N lines per insert (N − 1 model calls and one runtime slice)
BEFORE  (`afd_db/schema/20261108124600_billing_usage_lines.sql:68-71,95-97`, `20261108124610_billing_usage_daily.sql:57-59`, `20261108124620_billing_runs_daily.sql:44-46`)
```
  #  what runs for one INSERT of N lines         touches                    lock              RT
  1  the INSERT (insert_lines.sql, or the lines  billing.usage_lines        N new rows        1
     CTE of commit_report.sql / renew_batch.sql)
  –  trg_usage_lines_bump_budget, FOR EACH ROW   fleet.activity_counters    same row N times  0   N upserts + N fleet probes
  –  trg_usage_lines_add_daily, per statement    billing.usage_daily        rows              0   1
  –  trg_usage_lines_count_runs, per statement   billing.runs_daily         rows              0   1
  –  trg_usage_lines_debit_wallets, per statement billing.wallets           NO KEY UPDATE     0   2 (lock, update)
  Σ  1 statement · 1 round trip · N + 4 statements inside triggers · N versions of one counter row
```
The prior scan's "2N + 4" is not what the trigger source shows; it is N + 4.
AFTER
```
  –  trg_usage_lines_bump_budget, FOR EACH STATEMENT, REFERENCING NEW TABLE:
     INSERT … SELECT fleet_id, sum(charged_nanos) … GROUP BY fleet_id ON CONFLICT DO UPDATE
  Σ  1 statement · 1 round trip · 5 statements inside triggers · 1 version of the counter row
  and `billing.usage_lines.run_id` removed; the charges page reads `work_id`
```
```
ASCII flow
  BEFORE  INSERT N lines ─▶ row trigger ×N ─▶ counters v1…vN     ─▶ daily ─▶ runs ─▶ wallet
  AFTER   INSERT N lines ─▶ statement trigger ─▶ counters v1      ─▶ daily ─▶ runs ─▶ wallet
```
Bloat: the only row-level trigger among four, rewriting one counter row once per line. And
`run_id`: the three writers set it to NULL (`commit_report.sql:117`, `renew_batch.sql:141`) or omit
it (`insert_lines.sql:3-7`), while the charges page selects it
(`afd_billing/src/sql/select_tenant_charges_first.sql:1`, `…_after.sql:1`) and so always shows none.
Saving: 0 round trips. −(N − 1) trigger statements and −(N − 1) dead row versions of
`fleet.activity_counters` per metering insert; −1 column per line.
FK check: none; lines carry opaque ids by design, counters cascade from the fleet.
UUIDv7: `usage_lines.run_id` is the dead typed id column; `work_id` adheres and is the run.
Why safe / risk: low. Sums commute, so one grouped upsert equals N single ones; the wallet and the
two rollups already work this way on the same insert. Dropping `run_id` changes a wire field the
page reads: fill it from `work_id` in the two selects.
Test: the statement counter cannot see trigger statements (`afd_db/src/test_util/statements.rs`
counts top-level statements only), so prove it by result: an integration case inserting five lines
and asserting `budget_used_nanos` rose by their sum and `pg_stat_get_tuples_updated` on
`fleet.activity_counters` rose by 1.
Sign-off: ☐ yes ☐ no

### F15. `fleet.durable_task_inputs`: the item is the key
The small step; FS1 removes the table and makes this moot.
Path and frequency: per accepted task input
BEFORE  (`afd_fleet/src/durable_task/accept/sql/input.sql:1-3`, `afd_db/schema/20261108125200_fleet_durable_task_inputs.sql:19-32`)
```
  #  statement file        touches                     lock      RT
  1  accept/sql/input      fleet.durable_task_inputs   new row   1   VALUES ($1, $2, $3, $4, $1, …): id and
                                                                     durable_task_item_id are one bind
  Σ  1 statement · 1 round trip · 5 index writes: PK, uq (task, item), uq (task, sequence),
     idx item scope, uq fleet operation (when a receipt)
```
AFTER
```
  1  accept/sql/input      column gone; FK (id, fleet_id, workspace_id) → durable_task_items
  Σ  1 statement · 1 round trip · 3 index writes
```
```
ASCII flow
  BEFORE  inputs.id ══ inputs.durable_task_item_id ─▶ items.id      (two columns, one value, three indexes)
  AFTER   inputs.id ─────────────────────────────────▶ items.id      (parent-keyed row)
```
Bloat: a column that repeats the PK, a unique constraint the PK already implies
(`:23`), and an index (`:29`) that exists only to serve the FK on the repeated column.
Saving: 0 round trips; −2 index writes and −16 bytes per input. It also shortens the join in
`fleet.durable_task_person_allowed` (`20261108131900_connector_person_links.sql:55-56`) to `i.id = n.id`.
FK check: inputs → items stays valid, now on `id`; the PK is the referencing index. inputs → tasks unchanged.
UUIDv7: `inputs.id` adheres; SQL-ID's stated exception for a row keyed by its parent (`sql.md:196`)
is the shape, and the slot should say it.
Why safe / risk: low. This is the only insert into the table
(`grep -rn "INSERT INTO fleet.durable_task_inputs"` over `rustd/crates` returns one statement file), and
it binds one value to both columns. The prior scan's T5 finding is confirmed.
Test: `integration_durable_tasks` acceptance case unchanged, plus a schema assertion that the table
has no `durable_task_item_id` column.
Sign-off: ☐ yes ☐ no

### F16. `fleet.durable_task_person_allowed`: stop walking inputs for a task no Slack person touched
Path and frequency: per guard of a task-bound run, and twice per decision reservation. Not per run issue: `durable_task/run.rs` never calls it
BEFORE  (`afd_db/schema/20261108131900_connector_person_links.sql:41-68`; callers `durable_task/sql/run.sql:34`, `sql/replay_run.sql:34`, `decision/sql/context.sql:40`, `decision/sql/issue.sql:102`, `decision/sql/semantic_owner.sql:34`, `decision/sql/semantic_durable_task.sql:7`)
```
  #  work inside the caller's statement            touches                          probes
  1  target                                        fleet.durable_tasks PK           1
  2  origin item → its turn                        durable_task_items, thread.turns 2
  3  covered inputs → item → turn, per input       inputs range, items, turns       2N  (N = covered inputs)
  4  per distinct Slack sender                     person_links, installs,          ~5  each
     (connector.slack_person_allowed, :20-35)      workspaces, users, memberships
  Σ  0 extra round trips · 3 + 2N index probes + ~5 per sender · N is not capped
```
AFTER
```
  fleet.durable_tasks.slack_sourced BOOLEAN NOT NULL, set in the statements that insert the task
  (sql/insert_durable_task.sql) and move the input cursor (accept/sql/input_cursor.sql) when the
  source turn's producer is the Slack mention; the function answers TRUE from `target` when it is false
  Σ  1 probe for a task with no Slack sender · unchanged for one that has
```
```
ASCII flow
  BEFORE  guard ─▶ task ─▶ origin turn ─▶ input₁ turn ─▶ … ─▶ input_N turn ─▶ senders ─▶ allowed?
  AFTER   guard ─▶ task ─ slack_sourced? ─ no ─▶ allowed
                                         └ yes ─▶ the same walk
```
Bloat: a walk of every covered input on every guard, to learn that none came from Slack. One input
acceptance pays it three times (F5), one decision reservation twice (`context.sql:40`, then
`issue.sql:102`).
Saving: 0 round trips; 3 + 2N probes become 1 per guard for a task with no Slack sender.
FK check: none touched.
UUIDv7: `durable_tasks.id` — adheres.
Why safe / risk: **high — a security boundary, the owner's call.** A flag that is false when it
should be true skips a membership check. The invariant that would keep it correct: the flag is only
ever set, never cleared, and it is set in the same statement that makes the Slack turn part of the
task, under the task lock. It is also a derived fact, which SQL-ONEFACT asks to be justified. My
call: take F2 and F5 first, since they cut the calls, and FS1, which halves the walk with no new
fact; take this only if tasks with many inputs still show up.
Test: `integration_durable_tasks` case with a revoked Slack sender on a covered input still refused,
and a non-Slack task with 50 inputs whose guard touches `fleet.durable_task_inputs` zero times
(`pg_stat_user_tables.idx_scan` delta), since the statement counter does not see inside a function.
Sign-off: ☐ yes ☐ no

---

## Traced and left alone

- **Approval gate resolve** is one statement for the whole write
  (`afd_approval/src/sql/resolve_gate.sql:8-84`): fleet key share, thread, grant, gate update, grant
  update, pending count. Only the duplicate counters read is worth cutting (F10). A losing resolve
  pays one more read (`inbox/resolve/stood.rs:88-94`), by design.
- **Fleet create** (`afd_fleet_lifecycle/src/creation/create.rs:100-199`): fleet and thread already
  insert in one statement (`creation/sql/insert.sql:7-23`). The receipt's expire + insert cannot
  fold into an upsert because `thread.replay_receipts` refuses `UPDATE`.
- **Decision reservation** (`afd_fleet/src/durable_task/decision/allocate.rs:121-173`) is built as
  lock-free reads followed by one locking issue statement (`decision/sql/issue.sql:1-11`). I did not
  count its reads one by one. unverified: the exact number; a `Window` around `allocate` settles it.
- **Price book**: one read per renewal on the per-run path is removed by F4; the batch path already
  caches by catalogue version.
- **Runner run page** (`afd_fleet_ops/src/runner_runs.rs:53-86`): total, optional cursor, page — 2–3
  reads on one connection, an operator page. Leave.
- **Schedule fire** (`afd_cron/src/store/target.rs:56-65`, `afd_cron/src/fire/mod.rs:108-137`): one
  target read, then the thread reviewer's `turns.admit`. Leave.

## What the prior scan got right and wrong

| scan claim | result | evidence |
|---|---|---|
| inputs carry the item id twice | confirmed | `accept/sql/input.sql:1-2` |
| lock + read pair on the task row | confirmed | `durable_task/run.rs:87,113`; `durable_task/execution.rs:59,67` |
| `usage_lines.run_id` is always NULL | confirmed | `commit_report.sql:117`, `renew_batch.sql:141`, `insert_lines.sql:3-7` |
| write-only effect columns | confirmed for 3 of them | no statement file reads `source_item_id`, `github_repository_id`, `github_installation_id`; `original_run_id` and `original_runner_id` are read by `effects/sql/abandon.sql` and `report/profile.sql` |
| `durable_tasks.tenant_id` is write-only | wrong | `fk_durable_tasks_fleet_scope` uses it (`20261108125000_fleet_durable_tasks.sql:36-37`) |
| 2N + 4 trigger statements per metering insert | wrong, N + 4 | one row trigger and three statement triggers, line numbers in F14 |
| `idx_fleets_workspace_id_status_id` has no reader | wrong | `afd_fleet_lifecycle/src/sql/select_secret_access.sql:10-11` |
