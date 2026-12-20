-- One row per thing a run did. It lives as long as the turn it names: when the run row is
-- deleted, `run_id` reads NULL and the item stays.
-- `fleet_id` and `workspace_id` copy the run's scope, written once with it, so the detail
-- endpoint authorizes without joining the turn. Neither is a foreign key: an item is
-- deleted with its turn, which a fleet's deletion reaches through the thread, so a second
-- cascade would only add a check and an index entry to every insert. `fencing_token` is the run's fence, which
-- finds the run's head turn once `run_id` is NULL. `sequence` orders calls within one run. `turn_id` is the turn newest when the item's step began: the
-- run's own, or one its conversation folded in. `kind` and `status` hold the words
-- `af_wire::tool_detail::{ItemKind, ItemStatus}` spell; `tool` names the tool called, NULL for
-- an item that called none; `changes` holds an edit's `[{path, added, removed}]`, NULL for any
-- other item. `kind`, `tool`, `status` and `changes` are read by the item detail
-- (`afd_turns/src/view/history/select_tool_call.sql`). `idempotency_key` is the digest of a
-- call's turn, tool, and arguments as every run of the turn would ask it, NULL for an item no
-- idempotent call wrote: a replacement run asking a call a dead run landed finds its answer. `answer`
-- is the body that effect answered, NULL for an item no effect wrote: a retry and a
-- replacement replay it, and the run's record post, which rewrites `output`, never touches it.
CREATE TABLE loops.items (
    id                   UUID PRIMARY KEY,
    workspace_id         UUID    NOT NULL,
    fleet_id             UUID    NOT NULL,
    thread_id            UUID    NOT NULL,
    run_id               UUID,
    turn_id              UUID    NOT NULL,
    fencing_token        BIGINT  NOT NULL,
    sequence             BIGINT  NOT NULL,
    kind                 TEXT    NOT NULL,
    tool                 TEXT,
    status               TEXT    NOT NULL,
    arguments            JSONB   NOT NULL,
    truncated_arguments  BOOLEAN NOT NULL,
    output               TEXT    NOT NULL,
    output_line_count    BIGINT  NOT NULL,
    truncated            BOOLEAN NOT NULL,
    changes              JSONB,
    idempotency_key      TEXT,
    answer               TEXT,
    sources              JSONB,
    created_at           TIMESTAMPTZ(3)  NOT NULL,
    updated_at           TIMESTAMPTZ(3)  NOT NULL,
    -- An item outlives its run: the run's deletion leaves the item, naming no run.
    CONSTRAINT fk_items_run_id FOREIGN KEY (run_id)
        REFERENCES loops.runs (id) ON DELETE SET NULL,
    -- Cascades when its execution thread is purged; survives `loops.active_turns` -> `loops.done_turns` settlement.
    CONSTRAINT fk_items_thread_id FOREIGN KEY (thread_id)
        REFERENCES loops.threads (id) ON DELETE CASCADE,
    -- A retried post rewrites the rows it already wrote and adds none. NULLs are distinct,
    -- so the key holds while the run exists, which is while posts can arrive.
    CONSTRAINT uq_items_run_id_sequence
        UNIQUE (run_id, sequence)
);

CREATE INDEX idx_items_thread_id ON loops.items (thread_id);

CREATE INDEX idx_items_turn_id ON loops.items (turn_id);

-- A replacement run finds what a dead run of the turn asked the same way.
CREATE INDEX idx_items_idempotency_key ON loops.items (idempotency_key) WHERE idempotency_key IS NOT NULL;

-- Serves purged-run tool call lookups (`afd_turns/src/view/history/select_tool_call.sql`).
CREATE INDEX idx_items_fleet_fence_sequence_unlinked
    ON loops.items (fleet_id, fencing_token, sequence)
    WHERE run_id IS NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON loops.items TO api_runtime;
