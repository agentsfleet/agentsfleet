UPDATE thread.timers
SET cancelled_at = statement_timestamp(),
    updated_at = statement_timestamp()
WHERE durable_task_id = $1
  AND timer_type = $2
  AND cancelled_at IS NULL
  AND fired_at IS NULL
