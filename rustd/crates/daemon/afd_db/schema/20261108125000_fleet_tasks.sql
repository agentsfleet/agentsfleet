CREATE TABLE fleet.tasks (
    id                      UUID PRIMARY KEY,
    fleet_id                UUID NOT NULL,
    workspace_id            UUID NOT NULL,
    tenant_id               UUID NOT NULL,
    originating_task_item_id UUID NOT NULL,
    title                   TEXT NOT NULL,
    objective               TEXT NOT NULL,
    questions               JSONB NOT NULL,
    goal_hash               TEXT NOT NULL,
    target                  JSONB NOT NULL,
    status                  TEXT NOT NULL,
    resource_version        BIGINT NOT NULL CHECK (resource_version > 0),
    generation              BIGINT NOT NULL CHECK (generation > 0),
    stop_generation         BIGINT NOT NULL CHECK (stop_generation >= 0),
    input_sequence          BIGINT NOT NULL CHECK (input_sequence >= 0),
    covered_input_sequence  BIGINT NOT NULL CHECK (covered_input_sequence >= 0),
    commit_sequence         BIGINT NOT NULL CHECK (commit_sequence >= 0),
    confirmed_commit_sequence BIGINT NOT NULL CHECK (confirmed_commit_sequence >= 0),
    used_model_nanos        BIGINT NOT NULL CHECK (used_model_nanos >= 0),
    used_running_nanos      BIGINT NOT NULL CHECK (used_running_nanos >= 0),
    used_runs               INTEGER NOT NULL CHECK (used_runs >= 0),
    used_commits            INTEGER NOT NULL CHECK (used_commits >= 0),
    used_decision_calls     INTEGER NOT NULL CHECK (used_decision_calls >= 0),
    -- Optional reply channel `{"provider": "...", "address": "..."}`; NULL when unset.
    reply                   JSONB,
    terminal_at             TIMESTAMPTZ(3),
    created_at              TIMESTAMPTZ(3) NOT NULL,
    updated_at              TIMESTAMPTZ(3) NOT NULL,
    -- Its foreign key closes a cycle and is added with the checkpoint table.
    checkpoint_id           UUID,
    -- NULL means no plan allocated yet; otherwise a monotonic cursor.
    checkpoint_sequence     BIGINT CHECK (checkpoint_sequence >= 0),
    checkpoint_cleanup_at   TIMESTAMPTZ(3),
    -- Exact-head wait: `wait_head` and `wait_cancelled_at` stay typed for partial index lookups;
    -- `wait_state` holds `{"sequence": N, "checks": [...], "updated_at": "..."}` (NULL until armed).
    wait_head               TEXT,
    wait_state              JSONB,
    wait_cancelled_at       TIMESTAMPTZ(3),
    CONSTRAINT fk_tasks_thread FOREIGN KEY (id)
        REFERENCES loops.threads (id) ON DELETE CASCADE,
    CONSTRAINT fk_tasks_fleet_scope FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id) ON DELETE CASCADE,
    CONSTRAINT fk_tasks_item FOREIGN KEY (originating_task_item_id, fleet_id, workspace_id)
        REFERENCES fleet.task_items (id, fleet_id, workspace_id) ON DELETE CASCADE,
    CONSTRAINT uq_tasks_originating_task_item UNIQUE (originating_task_item_id),
    CONSTRAINT uq_tasks_id_scope UNIQUE (id, fleet_id, workspace_id),
    CONSTRAINT ck_tasks_input_coverage CHECK (covered_input_sequence <= input_sequence),
    CONSTRAINT ck_tasks_commit_coverage CHECK (confirmed_commit_sequence <= commit_sequence),
    CONSTRAINT ck_tasks_wait CHECK (
        (wait_head IS NULL) = (wait_state IS NULL)
        AND (wait_cancelled_at IS NULL OR wait_head IS NOT NULL))
) WITH (fillfactor = 70);

-- A check result finds the tasks waiting on its head (`durable_task/waits/sql/waiting_on_head.sql`).
CREATE INDEX idx_tasks_live_wait_head ON fleet.tasks (workspace_id, wait_head)
    WHERE wait_head IS NOT NULL AND wait_cancelled_at IS NULL;

-- Serves the fleet's ON DELETE CASCADE (`fk_tasks_fleet_scope`).
CREATE INDEX idx_tasks_fleet_id ON fleet.tasks (fleet_id);

GRANT SELECT, INSERT, UPDATE, DELETE ON fleet.tasks TO api_runtime;

CREATE INDEX idx_tasks_unfinished_created
    ON fleet.tasks (fleet_id, created_at DESC, id DESC)
    WHERE terminal_at IS NULL;

CREATE INDEX idx_tasks_checkpoint_cleanup ON fleet.tasks (checkpoint_cleanup_at, id)
    WHERE checkpoint_cleanup_at IS NOT NULL;

CREATE INDEX idx_tasks_checkpoint_id ON fleet.tasks (checkpoint_id, id)
    WHERE checkpoint_id IS NOT NULL;

-- Deferred, so an item's task is assigned in the transaction that creates the task.
ALTER TABLE fleet.task_items
    ADD CONSTRAINT fk_task_items_task_scope FOREIGN KEY (durable_task_id, fleet_id, workspace_id)
    REFERENCES fleet.tasks (id, fleet_id, workspace_id)
    DEFERRABLE INITIALLY DEFERRED;
