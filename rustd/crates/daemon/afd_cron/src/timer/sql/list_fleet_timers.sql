SELECT id, workspace_id, fleet_id, thread_id, schedule_id, durable_task_id,
       timer_type, prompt, fire_at, cancel_condition, cancel_sender_id,
       cron_expression, timezone, exact_timing, max_iterations, fired_count,
       daemon, created_by_run_id, cancelled_at, fired_at, created_at, updated_at
FROM thread.timers
WHERE fleet_id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
  AND timer_type = ANY($2::text[])
ORDER BY fire_at ASC, id ASC
LIMIT $3
