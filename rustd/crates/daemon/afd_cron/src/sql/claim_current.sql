UPDATE fleet.schedules
   SET sync_status = $3,
       resource_version = resource_version + 1,
       sync_token = $4,
       sync_run_expires_at = clock_timestamp() + $5::interval,
       last_error = NULL,
       updated_at = now()
 WHERE id = $1 AND fleet_id = $2
   AND ($6::uuid IS NULL OR EXISTS (
         SELECT 1 FROM fleet.fleets f
          WHERE f.id = fleet.schedules.fleet_id AND f.workspace_id = $6::uuid
       ))
   AND (sync_token IS NULL OR sync_run_expires_at IS NULL
        OR sync_run_expires_at <= clock_timestamp())
RETURNING
       id, fleet_id, source, provider_schedule_id, cron_expression,
       timezone, message, once, desired_status, sync_status, resource_version,
       sync_token, sync_run_expires_at, last_error, created_at, updated_at,
       fire_at
