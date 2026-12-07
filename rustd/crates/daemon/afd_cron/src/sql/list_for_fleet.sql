SELECT
       id, fleet_id, source, provider_schedule_id, cron_expression,
       timezone, message, once, desired_status, sync_status, resource_version,
       sync_token, sync_run_expires_at, last_error, created_at, updated_at,
       fire_at
  FROM fleet.schedules
 WHERE fleet_id = $1
   AND ($2::uuid IS NULL OR EXISTS (
         SELECT 1 FROM fleet.fleets f
          WHERE f.id = fleet.schedules.fleet_id AND f.workspace_id = $2::uuid
       ))
 ORDER BY created_at, id
