UPDATE runner.runners
SET degraded_reason = $2::text, updated_at = now()
WHERE id = $1 AND degraded_reason IS DISTINCT FROM $2::text
  AND ($3::text IS NULL OR (token_hash = $3 AND connection_id IS NOT NULL AND connection_id = $4::uuid AND status = $5))
