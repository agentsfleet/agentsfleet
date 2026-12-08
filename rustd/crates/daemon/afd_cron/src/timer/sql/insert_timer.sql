INSERT INTO thread.timers (
    id, workspace_id, fleet_id, thread_id, schedule_id, durable_task_id,
    timer_type, prompt, fire_at, cancel_condition, cancel_sender_id,
    cron_expression, timezone, exact_timing, max_iterations, fired_count,
    daemon, created_by_run_id, created_at, updated_at
)
VALUES (
    $1, $2, $3, $4, $5, $6,
    $7, $8, $9, $10, $11,
    $12, $13, $14, $15, 0,
    $16, $17, statement_timestamp(), statement_timestamp()
)
RETURNING id, workspace_id, fleet_id, thread_id, schedule_id, durable_task_id,
          timer_type, prompt, fire_at, cancel_condition, cancel_sender_id,
          cron_expression, timezone, exact_timing, max_iterations, fired_count,
          daemon, created_by_run_id, cancelled_at, fired_at, created_at, updated_at
