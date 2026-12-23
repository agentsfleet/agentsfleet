-- Publish only the verified object. Drop all provider receipts at completion.
UPDATE fleet.artifacts
SET received_bytes = $3, updated_at = now(),
    stored_at = CASE WHEN size_bytes = $3 THEN now() END,
    multipart_id = CASE WHEN size_bytes <> $3 THEN multipart_id END,
    part_etags = CASE WHEN size_bytes = $3 THEN '{}' ELSE array_append(part_etags, $5) END
WHERE id = $1 AND received_bytes = $2 AND stored_at IS NULL
    AND multipart_id IS NOT DISTINCT FROM $4
    AND interrupted_at IS NULL AND cancelled_at IS NULL AND expires_at > now()
