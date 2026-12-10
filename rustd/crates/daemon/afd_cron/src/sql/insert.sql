WITH owner AS (
    SELECT id FROM fleet.fleets WHERE id = $2 AND workspace_id = $11
)
INSERT INTO fleet.schedules
       (id, fleet_id, source, cron_expression, timezone, message, once,
        exact_timing, max_iterations, daemon, desired_status, resource_version,
        created_at, updated_at)
SELECT $1, owner.id, $3, $4, $5, $6, $7, $8, $9, $10, 'active', 1, now(), now()
  FROM owner
ON CONFLICT DO NOTHING
RETURNING
       id, fleet_id, source, cron_expression, timezone, message, once,
       exact_timing, max_iterations, daemon, desired_status, resource_version,
       created_at, updated_at, NULL::timestamptz(3) AS next_fire_at
