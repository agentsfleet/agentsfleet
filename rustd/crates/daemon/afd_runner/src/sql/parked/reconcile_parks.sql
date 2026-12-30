-- Clears dropped parks owned by $1 outside $2 (unless written inside $3 and not closing $4),
-- and returns every listed fleet with neither a park nor a live handoff on $1.
-- $1 runner_id · $2 listed_fleet_ids · $3 heartbeat_interval · $4 closing · $5 fleet_status_active
-- $6 run_status_active
WITH cleared AS (
    DELETE FROM runner.parks
    WHERE runner_id = $1
      AND ($4::boolean OR updated_at <= statement_timestamp() - $3::interval)
      AND NOT (thread_id = ANY($2::uuid[]))
)
SELECT listed AS fleet_id
FROM unnest($2::uuid[]) AS listed
WHERE NOT EXISTS (
    SELECT 1
    FROM loops.threads s
    JOIN fleet.fleets f ON f.id = s.fleet_id
    LEFT JOIN runner.parks p ON p.thread_id = s.id
    WHERE s.id = listed
      AND f.status = $5::text
      AND (p.runner_id = $1 OR (
          -- Issue consumes the park before the assigned worker takes it.
          -- Only the current chat run on the same runner can be that handoff.
          p.thread_id IS NULL AND s.id = s.fleet_id AND EXISTS (
              SELECT 1
              FROM loops.runs l
              LEFT JOIN runner.connections c ON c.id = l.active_connection_id
              WHERE l.id = s.active_run_id AND l.thread_id = s.id
                AND l.fencing_token = s.fencing_token
                AND l.runner_id = $1 AND l.status = $6::text
                AND l.durable_task_id IS NULL
                AND ((l.active_connection_id IS NULL AND l.run_expires_at > statement_timestamp())
                  OR (c.closed_at IS NULL AND c.heartbeat_expires_at > statement_timestamp()))
          )
      ))
)
