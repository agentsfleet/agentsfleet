-- Identifies active attempts reported by a host heartbeat that are cancelled, superseded, or missing.
-- $1 reported attempt ids · $2 runner_id · $3 active status
SELECT reported.id
FROM unnest($1::uuid[]) AS reported(id)
LEFT JOIN exec.attempts r ON r.id = reported.id
WHERE r.id IS NULL
   OR r.runner_id IS DISTINCT FROM $2
   OR r.status IS DISTINCT FROM $3
   OR r.cancel_requested_at IS NOT NULL
ORDER BY reported.id
