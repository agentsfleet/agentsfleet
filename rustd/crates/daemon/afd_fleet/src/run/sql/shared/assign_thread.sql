-- A fleet's chat lane assignment alone (test seam matching `assign_turn_head.sql`).
-- $1 fleet · $2 runner · $3 run lifetime · $4 how long a silent runner stays live ·
-- $5 the runner status that may run
WITH instant AS MATERIALIZED (
  SELECT clock_timestamp() AS checked_at
), prior AS MATERIALIZED (
  SELECT pk.expires_at > instant.checked_at AS parked,
         pk.runner_id AS keeper
  FROM runner.parks pk, instant
  WHERE pk.thread_id = $1::uuid
), won AS (
  UPDATE loops.threads s
  SET last_runner_id = $2,
      fencing_token  = s.fencing_token + 1,
      run_expires_at = (SELECT checked_at FROM instant) + $3::interval,
      active_connection_id = NULL,
      active_run_id = NULL,
      ready_at       = NULL,
      updated_at     = now()
  WHERE s.id = $1::uuid
    AND (CASE
           WHEN s.active_connection_id IS NULL THEN s.run_expires_at
           ELSE COALESCE(
             (SELECT CASE WHEN c.closed_at IS NULL THEN c.heartbeat_expires_at
                          ELSE LEAST(c.closed_at, c.heartbeat_expires_at) END
                FROM runner.connections c WHERE c.id = s.active_connection_id),
             s.run_expires_at
           )
         END) < (SELECT checked_at FROM instant)
    AND (NOT COALESCE((SELECT parked FROM prior), false)
         OR (SELECT keeper FROM prior) = $2
         OR NOT EXISTS (
              SELECT 1 FROM runner.runners r
              WHERE r.id = (SELECT keeper FROM prior)
                AND r.last_seen_at > (SELECT checked_at FROM instant) - $4::interval
                AND r.status = $5
                AND r.degraded_reason IS NULL))
  RETURNING s.fencing_token, s.run_expires_at
), cleared_park AS (
  DELETE FROM runner.parks pk
  WHERE pk.thread_id = $1::uuid
    AND EXISTS (SELECT 1 FROM won)
    AND (pk.runner_id <> $2 OR pk.expires_at <= (SELECT checked_at FROM instant))
)
SELECT w.fencing_token,
       w.run_expires_at,
       COALESCE((SELECT parked FROM prior), false) AS parked,
       (SELECT keeper FROM prior) AS keeper
FROM won w
