WITH instant AS MATERIALIZED (
  -- Capacity uses the fresh database clock after the host lock; issue returns its own saved timestamp.
  SELECT clock_timestamp() AS checked_at
)
SELECT instant.checked_at,
       (SELECT count(*) FROM loops.runs l
          LEFT JOIN runner.connections c ON c.id = l.active_connection_id
         WHERE l.runner_id = $1 AND l.status = $2
           AND (
             (l.active_connection_id IS NOT NULL AND c.closed_at IS NULL AND c.heartbeat_expires_at > instant.checked_at)
             OR (l.active_connection_id IS NULL AND l.run_expires_at > instant.checked_at)
           )) AS occupied,
       (SELECT count(*) FROM runner.parks p
         WHERE $4::boolean AND p.runner_id = $1
           AND p.expires_at > instant.checked_at
           -- Every other fleet's park: a chat lane's id is its fleet's.
           AND ($3::uuid IS NULL OR p.thread_id <> $3::uuid)) AS parked
FROM instant
