SELECT s.fleet_id, f.workspace_id, s.message, s.cron_expression, s.timezone, s.once,
       s.desired_status, f.status,
       (SELECT t.fire_at FROM thread.timers t
         WHERE t.schedule_id = s.id
           AND t.cancelled_at IS NULL AND t.fired_at IS NULL
         ORDER BY t.fire_at ASC LIMIT 1) AS scheduled_at
  FROM fleet.schedules s
  JOIN fleet.fleets f ON f.id = s.fleet_id
 WHERE s.id = $1
