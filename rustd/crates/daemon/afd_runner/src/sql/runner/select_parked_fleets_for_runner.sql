-- Fleets whose chat thread is currently parked on this silent runner.
-- $1 runner
SELECT DISTINCT s.fleet_id
FROM runner.parks p
JOIN loops.threads s ON s.id = p.thread_id
WHERE p.runner_id = $1
  AND p.expires_at > statement_timestamp()
ORDER BY s.fleet_id
