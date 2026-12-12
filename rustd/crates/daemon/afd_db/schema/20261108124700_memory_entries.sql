-- Reachable only through role `memory_runtime`, which api_runtime must SET ROLE into.
-- `workspace_id` copies the fleet's workspace, written once with the entry, because
-- memory_runtime has no grant on `fleet.fleets`.
-- `public`, named: a bare CREATE EXTENSION lands in the first schema of the
-- migrator's search_path, and `memory_runtime` resolves `<=>` only through `memory, public`.
CREATE EXTENSION IF NOT EXISTS vector WITH SCHEMA public;
GRANT USAGE ON SCHEMA public TO memory_runtime;

CREATE TABLE memory.entries (
    id                 UUID PRIMARY KEY,
    fleet_id           UUID    NOT NULL,
    workspace_id       UUID    NOT NULL,
    key                TEXT    NOT NULL,
    content            TEXT    NOT NULL,
    category           TEXT    NOT NULL,
    workspace_visible  BOOLEAN NOT NULL,
    created_at         TIMESTAMPTZ(3)  NOT NULL,
    updated_at         TIMESTAMPTZ(3)  NOT NULL,
    embedding          public.vector(1536),
    content_hash       TEXT,
    tsv                TSVECTOR,
    -- Composite FK proves `workspace_id` matches the fleet's workspace and cascades workspace
    -- deletes through `fleet.fleets` using `uq_entries_fleet_id_key`.
    CONSTRAINT fk_entries_fleet_workspace
        FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id) ON DELETE CASCADE,
    CONSTRAINT uq_entries_fleet_id_key UNIQUE (fleet_id, key)
);

CREATE INDEX idx_entries_fleet_id_category_updated_at
    ON memory.entries (fleet_id, category, updated_at DESC, id DESC);
CREATE INDEX idx_entries_fleet_id_created_at_key
    ON memory.entries (fleet_id, created_at DESC, key DESC);
CREATE INDEX idx_entries_fleet_id_updated_at_id
    ON memory.entries (fleet_id, updated_at DESC, id DESC);
CREATE INDEX idx_entries_workspace_id_shared_updated_at
    ON memory.entries (workspace_id, updated_at DESC, id DESC) WHERE workspace_visible;
CREATE INDEX idx_entries_embedding_hnsw
    ON memory.entries USING hnsw (embedding public.vector_cosine_ops) WHERE embedding IS NOT NULL;
CREATE INDEX idx_entries_tsv
    ON memory.entries USING gin (tsv) WHERE tsv IS NOT NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON memory.entries TO memory_runtime;

CREATE FUNCTION memory.window(p_fleet_id UUID, p_workspace_id UUID, p_reads BOOLEAN)
RETURNS TABLE (
    fleet_id          UUID,
    writer_fleet_name TEXT,
    key               TEXT,
    content           TEXT,
    category          TEXT,
    workspace_visible BOOLEAN,
    created_at        TIMESTAMPTZ(3),
    updated_at        TIMESTAMPTZ(3)
)
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog AS $$
    SELECT u.fleet_id, u.writer_fleet_name,
           u.key, u.content, u.category, u.workspace_visible, u.created_at, u.updated_at
    FROM (
        SELECT 0 AS bucket, e.id, e.fleet_id, NULL::TEXT AS writer_fleet_name,
               e.key, e.content, e.category, e.workspace_visible, e.created_at, e.updated_at
        FROM memory.entries e
        WHERE e.fleet_id = p_fleet_id
        UNION ALL
        SELECT 1 AS bucket, e.id, e.fleet_id, f.name AS writer_fleet_name,
               e.key, e.content, e.category, e.workspace_visible, e.created_at, e.updated_at
        FROM memory.entries e
        LEFT JOIN fleet.fleets f ON f.id = e.fleet_id
        WHERE p_reads
          AND e.workspace_id = p_workspace_id
          AND e.workspace_visible
          AND e.fleet_id <> p_fleet_id
    ) u
    ORDER BY u.bucket, u.updated_at DESC, u.id DESC
$$;

REVOKE ALL ON FUNCTION memory.window(UUID, UUID, BOOLEAN) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION memory.window(UUID, UUID, BOOLEAN) TO api_runtime, memory_runtime;
