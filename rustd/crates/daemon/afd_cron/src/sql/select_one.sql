SELECT id, fleet_id, source, cron_expression, timezone, message, once,
       exact_timing, max_iterations, daemon, desired_status, resource_version,
       created_at, updated_at, next_fire_at
  FROM (
    SELECT
           id, fleet_id, source, cron_expression, timezone, message, once,
           exact_timing, max_iterations, daemon, desired_status, resource_version,
           created_at, updated_at,
           (SELECT t.fire_at FROM loops.timers t
             WHERE t.schedule_id = fleet.schedules.id
               AND t.cancelled_at IS NULL AND t.fired_at IS NULL
             ORDER BY t.fire_at ASC LIMIT 1) AS next_fire_at
      FROM fleet.schedules
     WHERE id = $1 AND fleet_id = $2
       AND ($3::uuid IS NULL OR EXISTS (
             SELECT 1 FROM fleet.fleets f
              WHERE f.id = fleet.schedules.fleet_id AND f.workspace_id = $3::uuid
           ))
    UNION ALL
    SELECT
           t.id, t.fleet_id, 'fleet'::text AS source,
           COALESCE(t.cron_expression, '@once') AS cron_expression,
           COALESCE(t.timezone, 'UTC') AS timezone,
           t.prompt AS message,
           (t.timer_type = 'one_shot') AS once,
           t.exact_timing, t.max_iterations, t.daemon,
           'active'::text AS desired_status, 1::bigint AS resource_version,
           t.created_at, t.updated_at, t.fire_at AS next_fire_at
      FROM loops.timers t
     WHERE t.id = $1 AND t.fleet_id = $2
       AND t.schedule_id IS NULL
       AND t.cancelled_at IS NULL
       AND t.fired_at IS NULL
       AND t.timer_type IN ('one_shot', 'cron')
       AND ($3::uuid IS NULL OR EXISTS (
             SELECT 1 FROM fleet.fleets f
              WHERE f.id = t.fleet_id AND f.workspace_id = $3::uuid
           ))
  ) unified
 LIMIT 1
