-- Hybrid semantic + full-text memory columns on `memory.entries`, plus the
-- async turn-ingest queue `memory.ingest_jobs`.
-- Reachable only through `memory_runtime` (assumed by `api_runtime` via SET LOCAL ROLE).
-- `public`, named: a bare CREATE EXTENSION lands in the first schema of the
-- migrator's search_path, and `memory_runtime` resolves `<=>` only through `memory, public`.
CREATE EXTENSION IF NOT EXISTS vector WITH SCHEMA public;

GRANT USAGE ON SCHEMA public TO memory_runtime;

ALTER TABLE memory.entries
    ADD COLUMN embedding    public.vector(1536),
    ADD COLUMN content_hash TEXT,
    ADD COLUMN tsv          TSVECTOR;

CREATE INDEX idx_entries_embedding_hnsw
    ON memory.entries USING hnsw (embedding public.vector_cosine_ops)
    WHERE embedding IS NOT NULL;

CREATE INDEX idx_entries_tsv
    ON memory.entries USING gin (tsv)
    WHERE tsv IS NOT NULL;

-- Async queue for secret-scrubbed settled turns awaiting semantic fact compounding.
-- Composite FK proves `workspace_id` matches the fleet and cascades fleet/workspace
-- deletes through the `fleet_id` prefix of `uq_ingest_jobs_fleet_id_turn_id`.
CREATE TABLE memory.ingest_jobs (
    id              UUID PRIMARY KEY,
    fleet_id        UUID           NOT NULL,
    workspace_id    UUID           NOT NULL,
    turn_id         UUID           NOT NULL,
    payload_json    TEXT           NOT NULL,
    attempt_count   INT            NOT NULL,
    next_attempt_at TIMESTAMPTZ(3) NOT NULL,
    claimed_at      TIMESTAMPTZ(3),
    completed_at    TIMESTAMPTZ(3),
    abandoned_at    TIMESTAMPTZ(3),
    last_error      TEXT,
    created_at      TIMESTAMPTZ(3) NOT NULL,
    updated_at      TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT fk_ingest_jobs_fleet_workspace
        FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id) ON DELETE CASCADE,
    CONSTRAINT uq_ingest_jobs_fleet_id_turn_id UNIQUE (fleet_id, turn_id)
);

CREATE INDEX idx_ingest_jobs_pending
    ON memory.ingest_jobs (next_attempt_at, id)
    WHERE completed_at IS NULL AND abandoned_at IS NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON memory.ingest_jobs TO memory_runtime;
