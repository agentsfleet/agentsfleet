WITH owner AS (
    SELECT id FROM fleet.fleets WHERE id = $2 AND workspace_id = $14
)
INSERT INTO fleet.schedules
       (id, fleet_id, source, provider_schedule_id, cron_expression, timezone, message,
        desired_status, sync_status, resource_version, sync_token, sync_run_expires_at,
        last_error, created_at, updated_at, once)
SELECT $1, owner.id, $3, $4, $5, $6, $7, $8, $9, $10, $11,
       clock_timestamp() + $12::interval, NULL, now(), now(), $13
  FROM owner
ON CONFLICT DO NOTHING
RETURNING
       id, fleet_id, source, provider_schedule_id, cron_expression,
       timezone, message, once, desired_status, sync_status, resource_version,
       sync_token, sync_run_expires_at, last_error, created_at, updated_at,
       fire_at
