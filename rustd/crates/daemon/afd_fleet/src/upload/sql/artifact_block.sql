-- Fix the id before PUT. Retries after an ambiguous response reuse the same object.
INSERT INTO fleet.artifact_blocks AS b
    (id, artifact_id, workspace_id, start_byte, size_bytes, sha256, bucket_reference)
SELECT $1, f.id, f.workspace_id, $3, $4, $5, $6 FROM fleet.artifacts f
WHERE f.id = $2 AND f.received_bytes = $3 AND f.stored_at IS NULL
    AND f.cancelled_at IS NULL AND f.interrupted_at IS NULL AND f.expires_at > now()
FOR NO KEY UPDATE OF f
ON CONFLICT (artifact_id, start_byte) DO UPDATE SET id = b.id
WHERE b.sha256 = EXCLUDED.sha256 AND b.size_bytes = EXCLUDED.size_bytes
    AND b.bucket_reference = EXCLUDED.bucket_reference
RETURNING id
