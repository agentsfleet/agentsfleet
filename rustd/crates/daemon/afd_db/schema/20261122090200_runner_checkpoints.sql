-- One capture plan / recoverable generation per turn or durable task (generation drawn under owner lock).
CREATE TABLE runner.checkpoints (
    id UUID PRIMARY KEY,
    thread_id UUID NOT NULL REFERENCES loops.threads (id) ON DELETE CASCADE,
    turn_id UUID,
    durable_task_id UUID,
    fleet_id UUID NOT NULL,
    workspace_id UUID NOT NULL REFERENCES identity.workspaces (id) ON DELETE CASCADE,
    generation BIGINT NOT NULL CHECK (generation > 0),
    -- No FK on `owner_run_id`: checkpoints outlive settled runs.
    owner_run_id UUID NOT NULL,
    owner_fence BIGINT NOT NULL CHECK (owner_fence > 0),
    -- Kept typed for `ANY(c.page_ids)` joins in `chain_page.sql`.
    page_ids UUID[] NOT NULL,
    upload_budget_bytes BIGINT NOT NULL CHECK (upload_budget_bytes >= 0),
    uploaded_bytes BIGINT NOT NULL CHECK (uploaded_bytes >= 0),
    parent_checkpoint_id UUID,
    expected_head_checkpoint_id UUID,
    covered_fold_ids UUID[],
    root_nonce BYTEA,
    root_sealed BYTEA,
    repository TEXT,
    scope_id UUID,
    checkpoint_base_id UUID,
    -- Format, cipher, sizes, roots, and covered fold sequences.
    manifest JSONB NOT NULL,
    -- Sandbox execution environment (`NULL` for API-only checkpoints):
    -- `{"toolbox_digest", "engine", "guest_agent_digest"}`.
    runtime_env JSONB,
    -- Durable-task progress metadata (`NULL` for turn checkpoints):
    -- `{"durable_task_generation", "stop_generation", "mode", "commit_oid", "covered_input_sequence", "effect_watermark"}`.
    task_state JSONB,
    expires_at TIMESTAMPTZ(3) NOT NULL,
    ready_at TIMESTAMPTZ(3),
    abandoned_at TIMESTAMPTZ(3),
    created_at TIMESTAMPTZ(3) NOT NULL,
    updated_at TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT fk_checkpoints_durable_task FOREIGN KEY (durable_task_id, fleet_id, workspace_id)
        REFERENCES fleet.tasks (id, fleet_id, workspace_id) ON DELETE CASCADE,
    CONSTRAINT fk_checkpoints_base FOREIGN KEY (checkpoint_base_id, workspace_id, repository)
        REFERENCES runner.checkpoint_bases (id, workspace_id, repository),
    CONSTRAINT fk_checkpoints_parent FOREIGN KEY (parent_checkpoint_id, workspace_id)
        REFERENCES runner.checkpoints (id, workspace_id),
    CONSTRAINT uq_checkpoints_id_turn_id UNIQUE (id, turn_id),
    CONSTRAINT uq_checkpoints_id_durable_task_id UNIQUE (id, durable_task_id),
    -- Workspace first: scope reads walk it, and `(id, workspace_id)` foreign keys resolve through it.
    CONSTRAINT uq_checkpoints_workspace_id_id UNIQUE (workspace_id, id),
    CONSTRAINT ck_checkpoints_task_state CHECK (
        (durable_task_id IS NULL) = (task_state IS NULL)
        AND (durable_task_id IS NOT NULL OR repository IS NULL)
    ),
    CONSTRAINT ck_checkpoints_base_repository CHECK (checkpoint_base_id IS NULL OR repository IS NOT NULL),
    CONSTRAINT ck_checkpoints_durable_task_files CHECK (durable_task_id IS NULL OR (
        runtime_env IS NOT NULL AND cardinality(page_ids) > 0)),
    CONSTRAINT ck_checkpoints_api_only CHECK (runtime_env IS NOT NULL OR (
        cardinality(page_ids) = 0 AND upload_budget_bytes = 0)),
    CONSTRAINT ck_checkpoints_uploaded_within_budget CHECK (uploaded_bytes <= upload_budget_bytes),
    CONSTRAINT ck_checkpoints_turn_ready CHECK (turn_id IS NULL OR ready_at IS NULL OR (
        root_nonce IS NOT NULL AND root_sealed IS NOT NULL)),
    CONSTRAINT ck_checkpoints_disposition CHECK (ready_at IS NULL OR abandoned_at IS NULL)
);

-- One owner per row: each owner's keys hold only its rows, and one capture is in flight.
CREATE UNIQUE INDEX uq_checkpoints_turn_id_generation ON runner.checkpoints (turn_id, generation) WHERE turn_id IS NOT NULL;
CREATE UNIQUE INDEX uq_checkpoints_durable_task_id_generation ON runner.checkpoints (durable_task_id, generation)
    WHERE durable_task_id IS NOT NULL;
CREATE UNIQUE INDEX uq_checkpoints_turn_id_pending ON runner.checkpoints (turn_id)
    WHERE ready_at IS NULL AND abandoned_at IS NULL AND turn_id IS NOT NULL;
CREATE UNIQUE INDEX uq_checkpoints_durable_task_id_pending ON runner.checkpoints (durable_task_id)
    WHERE ready_at IS NULL AND abandoned_at IS NULL AND durable_task_id IS NOT NULL;
CREATE INDEX idx_checkpoints_thread_id ON runner.checkpoints (thread_id);
CREATE INDEX idx_checkpoints_parent_checkpoint_id ON runner.checkpoints (parent_checkpoint_id) WHERE parent_checkpoint_id IS NOT NULL;
CREATE INDEX idx_checkpoints_checkpoint_base_id ON runner.checkpoints (checkpoint_base_id) WHERE checkpoint_base_id IS NOT NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON runner.checkpoints TO api_runtime;

ALTER TABLE fleet.tasks ADD CONSTRAINT fk_tasks_checkpoint
    FOREIGN KEY (checkpoint_id, id) REFERENCES runner.checkpoints (id, durable_task_id)
    ON DELETE SET NULL (checkpoint_id) DEFERRABLE INITIALLY DEFERRED;
