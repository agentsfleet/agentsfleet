-- Enable pgvector, isolate the self-hosted Mem0 schema behind `mem0_runtime`,
-- and store async turn-settle memory ingestion jobs in `memory.ingest_jobs`.
CREATE EXTENSION IF NOT EXISTS vector;

CREATE SCHEMA IF NOT EXISTS mem0;

DO $$
BEGIN
    EXECUTE 'CREATE ROLE mem0_runtime NOLOGIN';
EXCEPTION
    WHEN duplicate_object OR unique_violation THEN
        NULL;
END
$$;

-- `mem0_runtime` reaches ONLY the `mem0` schema plus USAGE on `public` for
-- pgvector's `vector` type and operators. Zero grants on any product schema.
REVOKE ALL ON SCHEMA public, identity, fleet, runner, thread, exec, connector,
    model, billing, vault, memory, audit
FROM mem0_runtime;

GRANT USAGE ON SCHEMA public TO mem0_runtime;
GRANT ALL ON SCHEMA mem0 TO mem0_runtime, db_migrator;

REVOKE ALL ON SCHEMA mem0
FROM PUBLIC, api_runtime, memory_runtime, ops_readonly_human, ops_readonly_fleet;

-- Async queue for secret-scrubbed settled turns awaiting Mem0 fact extraction.
-- Reachable only through `memory_runtime` (assumed by `api_runtime` via SET LOCAL ROLE).
-- Composite FK proves `workspace_id` matches the fleet and cascades fleet/workspace
-- deletes through `idx_ingest_jobs_fleet_id_created_at`.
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

CREATE INDEX idx_ingest_jobs_fleet_id_created_at
    ON memory.ingest_jobs (fleet_id, created_at DESC, id DESC);

GRANT SELECT, INSERT, UPDATE, DELETE ON memory.ingest_jobs TO memory_runtime;
