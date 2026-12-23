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
    media_type TEXT NOT NULL,
    size_bytes BIGINT NOT NULL CHECK (size_bytes BETWEEN 0 AND 8388608),
    -- Publish validates lowercase hexadecimal and verifies the digest against the bytes.
    sha256 TEXT NOT NULL CHECK (octet_length(sha256) = 64),
    bucket_reference TEXT NOT NULL,
    stored_at TIMESTAMPTZ(3),
    created_at TIMESTAMPTZ(3) NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ(3) NOT NULL DEFAULT now(),
    CONSTRAINT fk_artifacts_fleet_workspace FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id) ON DELETE CASCADE,
    UNIQUE (turn_id, run_fence, slot),
    UNIQUE (turn_id, run_fence, reference)
);

CREATE INDEX idx_artifacts_fleet_workspace_turn ON fleet.artifacts (fleet_id, workspace_id, turn_id);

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

-- Reuse the private object purge queue, including fleet and workspace cascades.
CREATE TRIGGER trg_artifacts_record_purge BEFORE DELETE ON fleet.artifacts
    FOR EACH ROW EXECUTE FUNCTION fleet.uploads_record_purge();

GRANT SELECT, INSERT, UPDATE, DELETE ON fleet.artifacts TO api_runtime;
