-- A retry of the same logical assessment cannot qualify as a second group.
-- Refuse a superseded call even if two older scores happen to agree.
SELECT earlier.id
FROM runner.decision_calls earlier
WHERE earlier.original_run_id = $1 AND earlier.purpose = $2
  AND earlier.usage_sequence < $3 AND earlier.status = $4 AND earlier.accounted_at IS NOT NULL
  AND NOT EXISTS (
      SELECT 1 FROM runner.decision_calls later
      WHERE later.original_run_id = $1 AND later.purpose = $2
        AND later.usage_sequence > $3
  )
ORDER BY earlier.usage_sequence DESC
LIMIT 1
