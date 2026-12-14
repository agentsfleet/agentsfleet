-- Unified fenced execution threads for chat, durable tasks, and async subagents.
-- Chat threads carry `id = fleet_id`; durable task threads carry `id = durable_task_id`;
-- child subagent threads carry a minted UUIDv7 and non-null `parent_thread_id`.
-- `required_tags` stays solely on `fleet.fleets` (SQL-ONEFACT), joined at schedule claim.
-- Warm sandbox affinity lives separately in `runner.parks`.
-- `ready_at` is the STS-clean NULL marker indexed by `idx_threads_ready_schedule`:
-- non-NULL when idle with waiting `loops.active_turns` work, NULL while idle-empty or active.
-- `subagent_spec` holds immutable spawn-time subagent metadata for child threads.
CREATE TABLE loops.threads (
    id                   UUID PRIMARY KEY,
    workspace_id         UUID NOT NULL,
    fleet_id             UUID NOT NULL,
    tenant_id            UUID NOT NULL,
    parent_thread_id     UUID REFERENCES loops.threads (id) ON DELETE CASCADE,
    thread_type          TEXT NOT NULL,
    role_name            TEXT,
    model_override       TEXT,
    workspace_mode       TEXT,
    status               TEXT NOT NULL,
    fencing_token        BIGINT NOT NULL,
    active_run_id        UUID,
    last_runner_id       UUID REFERENCES runner.runners (id) ON DELETE SET NULL,
    active_connection_id UUID REFERENCES runner.connections (id) ON DELETE SET NULL,
    run_expires_at       TIMESTAMPTZ(3) NOT NULL,
    head_checkpoint_id   UUID,
    ready_at             TIMESTAMPTZ(3),
    subagent_spec        JSONB,
    created_at           TIMESTAMPTZ(3) NOT NULL,
    updated_at           TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT fk_threads_fleet_scope FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id) ON DELETE CASCADE
) WITH (fillfactor = 70);

-- Serves `FOR UPDATE SKIP LOCKED` disjoint thread claims across replicas.
CREATE INDEX idx_threads_ready_schedule
    ON loops.threads (ready_at ASC, id ASC)
    WHERE ready_at IS NOT NULL;

-- Serves fleet cascade deletes and per-fleet thread lookups.
CREATE INDEX idx_threads_fleet_id ON loops.threads (fleet_id);

-- Serves parent-thread cascade deletes and subagent trees.
CREATE INDEX idx_threads_parent_thread_id
    ON loops.threads (parent_thread_id)
    WHERE parent_thread_id IS NOT NULL;

-- Serves bulk reap when a host connection expires or is superseded.
CREATE INDEX idx_threads_active_connection_id
    ON loops.threads (active_connection_id)
    WHERE active_connection_id IS NOT NULL;

-- Serves `ON DELETE SET NULL` when an active run row is removed.
CREATE INDEX idx_threads_active_run_id
    ON loops.threads (active_run_id)
    WHERE active_run_id IS NOT NULL;

-- Serves foreign key SET NULL when a runner is deleted.
CREATE INDEX idx_threads_last_runner_id ON loops.threads (last_runner_id);

GRANT SELECT, INSERT, UPDATE, DELETE ON loops.threads TO api_runtime;
