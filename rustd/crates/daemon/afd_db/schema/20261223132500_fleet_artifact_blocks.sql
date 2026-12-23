-- Each block has an immutable private object and shares the upload purge worker.
CREATE TABLE fleet.artifact_blocks (
    id UUID PRIMARY KEY,
    artifact_id UUID NOT NULL REFERENCES fleet.artifacts (id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL,
    start_byte BIGINT NOT NULL CHECK (start_byte >= 0),
    size_bytes BIGINT NOT NULL CHECK (size_bytes >= 0),
    sha256 TEXT NOT NULL CHECK (octet_length(sha256) = 64),
    bucket_reference TEXT NOT NULL,
    created_at TIMESTAMPTZ(3) NOT NULL DEFAULT now(),
    UNIQUE (artifact_id, start_byte)
);

CREATE TRIGGER trg_artifact_blocks_record_purge BEFORE DELETE ON fleet.artifact_blocks
    FOR EACH ROW EXECUTE FUNCTION fleet.uploads_record_purge();

GRANT SELECT, INSERT, UPDATE, DELETE ON fleet.artifact_blocks TO api_runtime;
