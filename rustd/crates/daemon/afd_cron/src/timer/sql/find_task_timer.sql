-- A task's newest timer of one type and prompt, armed or fired, never a
-- cancelled one.
SELECT id, workspace_id, fleet_id, thread_id, schedule_id, durable_task_id,
       timer_type, prompt, fire_at, cancel_condition, cancel_sender_id,
       cron_expression, timezone, exact_timing, max_iterations, fired_count,
       daemon, created_by_run_id, cancelled_at, fired_at, created_at, updated_at
FROM loops.timers
WHERE durable_task_id = $1
  AND timer_type = $2
  AND prompt = $3
  AND cancelled_at IS NULL
ORDER BY created_at DESC, id DESC
LIMIT 1
