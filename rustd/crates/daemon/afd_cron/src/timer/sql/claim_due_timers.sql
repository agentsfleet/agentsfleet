SELECT id, workspace_id, fleet_id, thread_id, schedule_id, durable_task_id,
       timer_type, prompt, fire_at, cancel_condition, cancel_sender_id,
       cron_expression, timezone, exact_timing, max_iterations, fired_count,
       daemon, created_by_run_id, statement_timestamp() AS claimed_at
FROM thread.timers
WHERE cancelled_at IS NULL
  AND fired_at IS NULL
  AND fire_at <= statement_timestamp()
ORDER BY fire_at ASC, id ASC
LIMIT $1
FOR UPDATE SKIP LOCKED
