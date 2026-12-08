SELECT
       id, fleet_id, source, cron_expression, timezone, message, once,
       exact_timing, max_iterations, daemon, desired_status, resource_version,
       created_at, updated_at,
       (SELECT t.fire_at FROM thread.timers t
         WHERE t.schedule_id = fleet.schedules.id
           AND t.cancelled_at IS NULL AND t.fired_at IS NULL
         ORDER BY t.fire_at ASC LIMIT 1) AS next_fire_at
  FROM fleet.schedules
 WHERE fleet_id = $1
   AND ($2::uuid IS NULL OR EXISTS (
         SELECT 1 FROM fleet.fleets f
          WHERE f.id = fleet.schedules.fleet_id AND f.workspace_id = $2::uuid
       ))
 ORDER BY created_at, id
