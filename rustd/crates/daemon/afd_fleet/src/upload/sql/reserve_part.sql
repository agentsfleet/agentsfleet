-- Bind one upload ID and one possible payload per offset before touching the part.
UPDATE fleet.artifacts SET
    multipart_id = $3, bucket_reference = $4,
    part_sha256[$5] = $6, updated_at = now()
WHERE id = $1 AND received_bytes = $2 AND stored_at IS NULL
    AND interrupted_at IS NULL AND cancelled_at IS NULL AND expires_at > now()
    AND multipart_id IS NOT DISTINCT FROM $8
    AND (bucket_reference IS NULL OR bucket_reference = $4)
    AND (part_sha256[$5] IS NULL OR part_sha256[$5] = $6)
RETURNING CASE WHEN $7 THEN part_etags ELSE '{}'::text[] END
