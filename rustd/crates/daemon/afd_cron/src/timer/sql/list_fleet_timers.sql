-- One page of a fleet's armed timers of the types `$2`, the next to fire first.
-- It goes on after the row `($3, $4)` names, and ends at `$5` rows or once its
-- prompts pass `$6` bytes, so a page of long ones stays readable; it holds one
-- row at least. `has_next` says whether a row follows.
WITH ahead AS (
    SELECT *
      FROM loops.timers
     WHERE fleet_id = $1
       AND cancelled_at IS NULL
       AND fired_at IS NULL
       AND timer_type = ANY($2::text[])
       AND ($3::timestamptz IS NULL OR (fire_at, id) > ($3, $4::uuid))
     ORDER BY fire_at ASC, id ASC
     LIMIT $5::bigint + 1
),
page AS (
    SELECT ahead.*,
           row_number() OVER soonest_first AS place,
           sum(octet_length(prompt)) OVER soonest_first AS filled,
           lead(id) OVER soonest_first IS NOT NULL AS has_next
      FROM ahead
    WINDOW soonest_first AS (ORDER BY fire_at, id)
)
SELECT id, workspace_id, fleet_id, thread_id, schedule_id, durable_task_id,
       timer_type, prompt, fire_at, cancel_condition, cancel_sender_id,
       cron_expression, timezone, exact_timing, max_iterations, fired_count,
       daemon, created_by_run_id, cancelled_at, fired_at, created_at, updated_at,
       has_next
  FROM page
 WHERE place <= $5::bigint
   AND (place = 1 OR filled <= $6::bigint)
 ORDER BY place
