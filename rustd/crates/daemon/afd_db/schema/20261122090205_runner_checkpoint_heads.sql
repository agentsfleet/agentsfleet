-- Mutable turn-checkpoint recovery head detached from `loops.active_turns` and append-only
-- `loops.done_turns` so recovery heads survive settlement through 7-day retention and
-- question-answer resumes without mutating cold transcript rows. Keyed by `turn_id`
-- (SQL-ID exception: at most one recovery head per checkpointing root turn).
CREATE TABLE runner.checkpoint_heads (
    turn_id                     UUID PRIMARY KEY,
    thread_id                   UUID NOT NULL REFERENCES loops.threads (id) ON DELETE CASCADE,
    workspace_id                UUID NOT NULL REFERENCES identity.workspaces (id) ON DELETE CASCADE,
    head_checkpoint_id          UUID,
    next_checkpoint_generation  BIGINT NOT NULL CHECK (next_checkpoint_generation > 0),
    created_at                  TIMESTAMPTZ(3) NOT NULL,
    updated_at                  TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT fk_checkpoint_heads_head_checkpoint
        FOREIGN KEY (head_checkpoint_id, turn_id)
        REFERENCES runner.checkpoints (id, turn_id)
        ON DELETE SET NULL (head_checkpoint_id) DEFERRABLE INITIALLY DEFERRED
) WITH (fillfactor = 70);

-- Serves fleet/thread cascade deletes.
CREATE INDEX idx_checkpoint_heads_thread_id ON runner.checkpoint_heads (thread_id);

-- Serves `ON DELETE SET NULL` when a checkpoint row is deleted.
CREATE INDEX idx_checkpoint_heads_head_checkpoint
    ON runner.checkpoint_heads (head_checkpoint_id, turn_id)
    WHERE head_checkpoint_id IS NOT NULL;

-- Serves workspace key-rotation locks and workspace cascade deletes.
CREATE INDEX idx_checkpoint_heads_workspace_id ON runner.checkpoint_heads (workspace_id);

GRANT SELECT, INSERT, UPDATE, DELETE ON runner.checkpoint_heads TO api_runtime;
