UPDATE fleet.schedules
   SET cron_expression  = COALESCE($3, cron_expression),
       timezone         = COALESCE($4, timezone),
       message          = COALESCE($5, message),
       desired_status   = COALESCE($6, desired_status),
       exact_timing     = COALESCE($7, exact_timing),
       max_iterations   = COALESCE($8, max_iterations),
       daemon           = COALESCE($9, daemon),
       resource_version = resource_version + 1,
       updated_at       = now()
 WHERE id = $1 AND fleet_id = $2
   AND ($10::uuid IS NULL OR EXISTS (
         SELECT 1 FROM fleet.fleets f
          WHERE f.id = fleet.schedules.fleet_id AND f.workspace_id = $10::uuid
       ))
RETURNING
       id, fleet_id, source, cron_expression, timezone, message, once,
       exact_timing, max_iterations, daemon, desired_status, resource_version,
       created_at, updated_at, NULL::timestamptz(3) AS next_fire_at
