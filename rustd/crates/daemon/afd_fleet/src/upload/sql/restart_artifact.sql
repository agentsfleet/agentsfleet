-- A provider can expire an unfinished session before the runner returns.
UPDATE fleet.artifacts
SET multipart_id = NULL, received_bytes = 0, part_etags = DEFAULT,
    part_sha256 = DEFAULT, updated_at = now()
WHERE id = $1 AND multipart_id = $2 AND received_bytes = $3 AND stored_at IS NULL
    AND cancelled_at IS NULL AND expires_at > now()
