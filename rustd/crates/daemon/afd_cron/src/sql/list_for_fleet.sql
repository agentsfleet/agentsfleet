-- One page of a fleet's schedules, and of the timers no schedule owns, oldest
-- first. It goes on after the row `($3, $4)` names, and ends at `$5` rows or
-- once its messages pass `$6` bytes, so a page of long ones stays readable; it
-- holds one row at least. `has_next` says whether a row follows.
WITH unified AS (
    SELECT s.id, s.fleet_id, s.source, s.cron_expression, s.timezone, s.message, s.once,
           s.exact_timing, s.max_iterations, s.daemon, s.desired_status, s.resource_version,
           s.created_at, s.updated_at,
           (SELECT t.fire_at FROM loops.timers t
             WHERE t.schedule_id = s.id
               AND t.cancelled_at IS NULL AND t.fired_at IS NULL
             ORDER BY t.fire_at ASC LIMIT 1) AS next_fire_at
      FROM fleet.schedules s
     WHERE s.fleet_id = $1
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
     WHERE t.fleet_id = $1
       AND t.schedule_id IS NULL
       AND t.cancelled_at IS NULL
       AND t.fired_at IS NULL
       AND t.timer_type IN ('one_shot', 'cron')
),
ahead AS (
    SELECT *
      FROM unified
     WHERE EXISTS (SELECT 1 FROM fleet.fleets f WHERE f.id = $1 AND f.workspace_id = $2)
       AND ($3::timestamptz IS NULL OR (created_at, id) > ($3, $4::uuid))
     ORDER BY created_at, id
     LIMIT $5::bigint + 1
),
page AS (
    SELECT ahead.*,
           row_number() OVER oldest_first AS place,
           sum(octet_length(message)) OVER oldest_first AS filled,
           lead(id) OVER oldest_first IS NOT NULL AS has_next
      FROM ahead
    WINDOW oldest_first AS (ORDER BY created_at, id)
)
SELECT id, fleet_id, source, cron_expression, timezone, message, once,
       exact_timing, max_iterations, daemon, desired_status, resource_version,
       created_at, updated_at, next_fire_at, has_next
  FROM page
 WHERE place <= $5::bigint
   AND (place = 1 OR filled <= $6::bigint)
 ORDER BY place
