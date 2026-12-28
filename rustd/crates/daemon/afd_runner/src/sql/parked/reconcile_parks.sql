-- Clears dropped parks owned by $1 outside $2 (unless written inside $3 and not closing $4),
-- and returns every fleet in $2 that $1 should release (not actively parked on $1 for an active fleet $5).
-- $1 runner_id · $2 listed_fleet_ids · $3 heartbeat_interval · $4 closing · $5 fleet_status_active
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
    FROM runner.parks p
    JOIN loops.threads s ON s.id = p.thread_id
    JOIN fleet.fleets f ON f.id = s.fleet_id
    WHERE p.thread_id = listed
      AND p.runner_id = $1
      AND f.status = $5::text
)
