UPDATE runner.runners
SET capability_report = $2::jsonb, degraded_reason = $3::text, updated_at = now()
WHERE id = $1
  AND ($4::text IS NULL OR (token_hash = $4 AND connection_id IS NOT NULL AND connection_id = $5::uuid AND status = $6))
