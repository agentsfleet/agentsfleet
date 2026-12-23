-- Compare and advance only the exact verified prefix. Retirement cascades to blocks.
UPDATE fleet.artifacts
SET received_bytes = $3, updated_at = now(),
    stored_at = CASE WHEN size_bytes = $3 THEN now() END
WHERE id = $1 AND received_bytes = $2 AND stored_at IS NULL
    AND interrupted_at IS NULL AND cancelled_at IS NULL AND expires_at > now()
