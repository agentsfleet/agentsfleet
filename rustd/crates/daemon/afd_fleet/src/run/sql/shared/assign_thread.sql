-- A fleet's thread assignment alone, as the `won_thread` step of `../run/assign_turn_head.sql`
-- runs it. A thread's id is its fleet's.
-- $1 fleet · $2 runner · $3 run lifetime · $4 how long a silent runner stays live ·
-- $5 the runner status that may run
WITH instant AS MATERIALIZED (
  SELECT clock_timestamp() AS checked_at
), prior AS MATERIALIZED (
  SELECT pk.expires_at > instant.checked_at AS parked,
         pk.runner_id AS keeper
  FROM runner.parks pk, instant
  WHERE pk.lane_id = $1::uuid
), won AS (
  INSERT INTO thread.threads AS s
    (id, fleet_id, last_runner_id, fencing_token, run_expires_at, active_conn_id,
     created_at, updated_at)
  SELECT $1::uuid, $1::uuid, $2, 1,
         instant.checked_at + $3::interval, NULL, now(), now()
  FROM instant
  ON CONFLICT (id) DO UPDATE
    SET last_runner_id = EXCLUDED.last_runner_id,
        fencing_token  = s.fencing_token + 1,
        run_expires_at = EXCLUDED.run_expires_at,
        active_conn_id = NULL,
        updated_at     = now()
    WHERE (CASE
             WHEN s.active_conn_id IS NULL THEN s.run_expires_at
             ELSE COALESCE(
               (SELECT CASE WHEN c.closed_at IS NULL THEN c.lease_expires_at
                            ELSE LEAST(c.closed_at, c.lease_expires_at) END
                  FROM runner.connections c WHERE c.id = s.active_conn_id),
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
  WHERE pk.lane_id = $1::uuid
    AND EXISTS (SELECT 1 FROM won)
    AND (pk.runner_id <> $2 OR pk.expires_at <= (SELECT checked_at FROM instant))
)
SELECT w.fencing_token,
       w.run_expires_at,
       COALESCE((SELECT parked FROM prior), false) AS parked,
       (SELECT keeper FROM prior) AS keeper
FROM won w
