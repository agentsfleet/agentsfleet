-- One output version per producing run and final-answer destination. Outputs
-- never enter the upload list used to populate later sandboxes.
CREATE TABLE fleet.artifacts (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL,
    fleet_id UUID NOT NULL,
    turn_id UUID NOT NULL,
    run_id UUID NOT NULL,
    run_fence BIGINT NOT NULL,
    slot BIGINT NOT NULL CHECK (slot >= 0),
    call_number BIGINT NOT NULL CHECK (call_number > 0),
    reference TEXT NOT NULL CHECK (octet_length(reference) BETWEEN 12 AND 1024),
    size_bytes BIGINT NOT NULL CHECK (size_bytes >= 0),
    -- The manifest validates lowercase hexadecimal and verifies the digest against the bytes.
    sha256 TEXT NOT NULL CHECK (octet_length(sha256) = 64),
    received_bytes BIGINT NOT NULL DEFAULT 0 CHECK (received_bytes BETWEEN 0 AND size_bytes),
    bucket_reference TEXT,
    -- Only an unfinished native upload needs its opaque session and ordered receipts.
    multipart_id TEXT,
    part_etags TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    -- Verify retries and requested ranges independently of the provider's opaque ETag.
    part_sha256 TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    interrupted_at TIMESTAMPTZ(3),
    cancelled_at TIMESTAMPTZ(3),
    expires_at TIMESTAMPTZ(3) NOT NULL,
    stored_at TIMESTAMPTZ(3),
    created_at TIMESTAMPTZ(3) NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ(3) NOT NULL DEFAULT now(),
    CONSTRAINT fk_artifacts_fleet_workspace FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id) ON DELETE CASCADE,
    UNIQUE (turn_id, run_fence, slot),
    UNIQUE (turn_id, run_fence, reference)
);

CREATE INDEX idx_artifacts_fleet_workspace_turn ON fleet.artifacts (fleet_id, workspace_id, turn_id);

CREATE INDEX idx_artifacts_expiry ON fleet.artifacts (expires_at) WHERE stored_at IS NULL AND bucket_reference IS NOT NULL;

-- A turn moves between two ledgers. Only the terminal row authorizes reads.
-- Retire superseded reservations when the winning run settles.
-- Process each settlement or retention batch in one indexed delete. Even
-- turns with no output can arrive in a large history import.
CREATE FUNCTION fleet.artifacts_retire() RETURNS trigger AS $$
BEGIN
    DELETE FROM fleet.artifacts AS f USING affected AS t
     WHERE f.turn_id = t.id
       AND (TG_OP <> 'INSERT' OR f.run_fence IS DISTINCT FROM t.run_fence
            OR t.answer_text IS NULL OR t.failure_reason IS NOT NULL);
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_artifacts_settle AFTER INSERT ON loops.done_turns
    REFERENCING NEW TABLE AS affected
    FOR EACH STATEMENT EXECUTE FUNCTION fleet.artifacts_retire();
CREATE TRIGGER trg_artifacts_retire AFTER DELETE ON loops.done_turns
    REFERENCING OLD TABLE AS affected
    FOR EACH STATEMENT EXECUTE FUNCTION fleet.artifacts_retire();

-- A cancel, expiry or cascade can race CompleteMultipartUpload. Retire both
-- the unfinished session and the single object through the existing purge queue.
CREATE FUNCTION fleet.artifacts_record_purge() RETURNS trigger AS $$
BEGIN
    INSERT INTO runner.checkpoint_purges AS p (checkpoint_object_id, workspace_id, bucket_reference,
        multipart_id, next_attempt_at, created_at, updated_at)
    VALUES (OLD.id, OLD.workspace_id, OLD.bucket_reference, OLD.multipart_id, now(), now(), now())
    ON CONFLICT (checkpoint_object_id) DO UPDATE SET
        multipart_id = COALESCE(EXCLUDED.multipart_id, p.multipart_id),
        next_attempt_at = now(),
        updated_at = GREATEST(clock_timestamp(), p.updated_at + make_interval(secs => 0.001));
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_artifacts_record_purge AFTER DELETE ON fleet.artifacts
    FOR EACH ROW WHEN (OLD.bucket_reference IS NOT NULL) EXECUTE FUNCTION fleet.artifacts_record_purge();
CREATE TRIGGER trg_artifacts_release_bucket AFTER UPDATE OF bucket_reference ON fleet.artifacts
    FOR EACH ROW WHEN (OLD.bucket_reference IS NOT NULL AND NEW.bucket_reference IS NULL)
    EXECUTE FUNCTION fleet.artifacts_record_purge();

GRANT SELECT, INSERT, UPDATE, DELETE ON fleet.artifacts TO api_runtime;
