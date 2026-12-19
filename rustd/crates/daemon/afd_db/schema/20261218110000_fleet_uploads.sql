-- One uploaded file attached to a fleet conversation. Raw bytes live in the private R2 bucket
-- configured under `[checkpoint.storage]` (server-side encrypted at rest); Postgres holds the
-- durable pointer, proven media type, plaintext SHA-256 digest, and `stored_at` authority marker.
--
-- Readers:
-- - `afd_fleet::upload::sql::list_by_ids` reads `id, name, media_type, size_bytes, sha256,
--   bucket_reference` for turn reads and run download link signing.
-- - `afd_turns::sql::admit_one` reads `id, fleet_id, workspace_id, stored_at` at turn admission.
-- - `fleet.uploads_record_purge` reads `id, workspace_id, bucket_reference` on delete.
--
-- Why its own table: a turn may carry an uncapped number of files, and each file owns its own
-- bucket object lifecycle, SHA-256 integrity record, and delete-to-purge trigger.
CREATE TABLE fleet.uploads (
    id               UUID PRIMARY KEY,
    workspace_id     UUID NOT NULL,
    fleet_id         UUID NOT NULL,
    -- Verbatim filename as sent by the caller; NULL when unnamed.
    name             TEXT,
    media_type       TEXT NOT NULL,
    -- Canonical constant: afd_fleet::upload::MAX_UPLOAD_BYTES (20 MiB ceiling).
    size_bytes       BIGINT NOT NULL CHECK (size_bytes >= 0 AND size_bytes <= 20971520),
    sha256           TEXT NOT NULL,
    bucket_reference TEXT NOT NULL,
    -- NULL marker: NULL until the bucket create-only write succeeds; set to `now()` once durable.
    stored_at        TIMESTAMPTZ(3),
    created_at       TIMESTAMPTZ(3) NOT NULL,
    updated_at       TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT fk_uploads_fleet_workspace
        FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id) ON DELETE CASCADE
);

-- Indexed fleet-scoped lookup and cascade path when a fleet or workspace is deleted.
CREATE INDEX idx_uploads_fleet_workspace
    ON fleet.uploads (fleet_id, workspace_id, id);

CREATE FUNCTION fleet.uploads_record_purge() RETURNS trigger AS $$
BEGIN
    INSERT INTO runner.checkpoint_purges (checkpoint_object_id, workspace_id, bucket_reference,
        next_attempt_at, created_at, updated_at)
    VALUES (OLD.id, OLD.workspace_id, OLD.bucket_reference, now(), now(), now())
    ON CONFLICT (checkpoint_object_id) DO NOTHING;
    RETURN OLD;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_uploads_record_purge BEFORE DELETE ON fleet.uploads
    FOR EACH ROW EXECUTE FUNCTION fleet.uploads_record_purge();

GRANT SELECT, INSERT, UPDATE, DELETE ON fleet.uploads TO api_runtime;
