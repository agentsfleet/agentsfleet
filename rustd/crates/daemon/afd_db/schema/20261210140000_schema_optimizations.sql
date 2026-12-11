-- Tier 1 & Tier 2 schema optimizations proven against Postgres 19 EXPLAIN ANALYZE:
--   1. Add missing hot-path partial indexes on `exec.inbox` (producer dedupe) and
--      `exec.attempts` (unsettled reaper scan, literal-free per RULE STS).
--   2. Align `idx_timers_due` and `idx_entries_fleet_id_category_updated_at` with
--      their exact `ORDER BY` clauses to eliminate sorts.
--   3. Drop prefix-redundant indexes and the unused `exec.lanes.next_ckpt_gen` column.
--   4. Index unindexed `ON DELETE CASCADE` / `ON DELETE SET NULL` foreign keys.
--   5. Collapse `fleet.fleets` dual composite unique constraints by standardizing
--      child fleet FKs onto `(fleet_id, workspace_id)`.

-- 1. Hot-path partial indexes.
CREATE INDEX idx_inbox_producer_producer_key
    ON exec.inbox (producer, producer_key)
    WHERE producer_key IS NOT NULL;

CREATE INDEX idx_attempts_unsettled_expires
    ON exec.attempts (status, run_expires_at, id)
    WHERE settled_at IS NULL;

-- 2. Sort-free ordering indexes matching `claim_due_timers.sql` and `list_facts.sql`.
DROP INDEX thread.idx_timers_due;
CREATE INDEX idx_timers_due
    ON thread.timers (fire_at, id)
    WHERE cancelled_at IS NULL AND fired_at IS NULL;

DROP INDEX memory.idx_entries_fleet_id_category_updated_at;
CREATE INDEX idx_entries_fleet_id_category_updated_at
    ON memory.entries (fleet_id, category, updated_at DESC, id DESC);

-- 3. Drop prefix-redundant indexes and unused column.
DROP INDEX exec.idx_messages_lane_id;
DROP INDEX fleet.idx_durable_task_items_fleet_id;

ALTER TABLE exec.lanes DROP COLUMN next_ckpt_gen;

-- 4. Index unindexed `ON DELETE CASCADE` / `ON DELETE SET NULL` foreign keys.
CREATE INDEX idx_timers_workspace_id
    ON thread.timers (workspace_id)
    WHERE workspace_id IS NOT NULL;

CREATE INDEX idx_tenant_models_secret_scope
    ON model.tenant_models (secret_id, workspace_id)
    WHERE secret_id IS NOT NULL;

CREATE INDEX idx_lanes_active_attempt_id
    ON exec.lanes (active_attempt_id)
    WHERE active_attempt_id IS NOT NULL;

CREATE INDEX idx_platform_defaults_source_workspace_id
    ON model.platform_defaults (source_workspace_id)
    WHERE source_workspace_id IS NOT NULL;

CREATE INDEX idx_durable_tasks_checkpoint_id
    ON fleet.durable_tasks (checkpoint_id, id)
    WHERE checkpoint_id IS NOT NULL;

CREATE INDEX idx_checkpoint_heads_head_checkpoint
    ON runner.checkpoint_heads (head_checkpoint_id, turn_id)
    WHERE head_checkpoint_id IS NOT NULL;

CREATE INDEX idx_inbox_durable_task_scope
    ON exec.inbox (durable_task_id, fleet_id, workspace_id)
    WHERE durable_task_id IS NOT NULL;

-- 5. Tier 2: collapse dual composite unique indexes on `fleet.fleets`.
-- `fleet.fleets` already proves `(workspace_id, tenant_id) -> identity.workspaces`,
-- so `(fleet_id, workspace_id)` uniquely determines `tenant_id`.
ALTER TABLE exec.lanes
    DROP CONSTRAINT fk_lanes_fleet_scope,
    ADD CONSTRAINT fk_lanes_fleet_scope
        FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id)
        ON DELETE CASCADE;

ALTER TABLE fleet.durable_tasks
    DROP CONSTRAINT fk_durable_tasks_fleet_scope,
    ADD CONSTRAINT fk_durable_tasks_fleet_scope
        FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id)
        ON DELETE CASCADE;

ALTER TABLE runner.decision_payloads
    DROP CONSTRAINT fk_decision_payloads_fleet_scope,
    ADD CONSTRAINT fk_decision_payloads_fleet_scope
        FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id)
        ON DELETE CASCADE;

ALTER TABLE fleet.fleets
    DROP CONSTRAINT uq_fleets_id_workspace_id_tenant_id;
