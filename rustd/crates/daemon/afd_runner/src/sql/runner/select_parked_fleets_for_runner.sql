-- Fleets whose chat thread is currently parked on this silent runner.
-- $1 runner
SELECT DISTINCT fleet_id
FROM thread.threads
WHERE last_runner_id = $1
  AND park_expires_at > statement_timestamp()
ORDER BY fleet_id
