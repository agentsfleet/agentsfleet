WITH instant AS MATERIALIZED (
  SELECT clock_timestamp() AS checked_at
), released AS (
  UPDATE loops.threads s
  SET run_expires_at = clock_timestamp() - interval '1 millisecond',
      active_connection_id = NULL,
      active_run_id = NULL,
      status = $5,
      ready_at = CASE WHEN EXISTS (SELECT 1 FROM loops.active_turns i WHERE i.thread_id = s.id)
                      THEN GREATEST(
                          (SELECT MIN(i.created_at) FROM loops.active_turns i WHERE i.thread_id = s.id),
                          clock_timestamp()
                      ) END,
      updated_at = now()
  WHERE s.id = $1 AND s.fencing_token = $2
  RETURNING WITH (OLD AS prior)
            s.id,
            s.fleet_id,
            s.last_runner_id,
            (s.id = s.fleet_id
             AND (CASE
                    WHEN prior.active_connection_id IS NULL THEN prior.run_expires_at
                    ELSE COALESCE(
                      (SELECT CASE WHEN c.closed_at IS NULL THEN c.heartbeat_expires_at
                                   ELSE LEAST(c.closed_at, c.heartbeat_expires_at) END
                         FROM runner.connections c WHERE c.id = prior.active_connection_id),
                      prior.run_expires_at
                    )
                  END) > (SELECT checked_at FROM instant)
             AND COALESCE($3::timestamptz > (SELECT checked_at FROM instant), FALSE)) AS accept_park,
            CASE
              WHEN $3::timestamptz > (SELECT checked_at FROM instant)
              THEN LEAST($3::timestamptz, (SELECT checked_at FROM instant) + $4::interval)
            END AS capped_park
), upserted AS (
  INSERT INTO runner.parks (thread_id, runner_id, expires_at, created_at, updated_at)
  SELECT r.id, r.last_runner_id, r.capped_park, now(), now()
  FROM released r
  WHERE r.accept_park AND r.last_runner_id IS NOT NULL AND r.capped_park IS NOT NULL
  ON CONFLICT (thread_id) DO UPDATE
    SET runner_id = EXCLUDED.runner_id,
        expires_at = EXCLUDED.expires_at,
        updated_at = now()
  RETURNING expires_at
), cleared AS (
  DELETE FROM runner.parks pk
  USING released r
  WHERE pk.thread_id = r.id AND NOT r.accept_park
)
SELECT (SELECT expires_at FROM upserted) AS park_expires_at
FROM released
