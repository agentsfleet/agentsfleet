SELECT
    COUNT(*)::bigint AS total,
    COUNT(*) FILTER (WHERE cancelled_at IS NULL AND fired_at IS NULL)::bigint AS active
FROM thread.timers
WHERE durable_task_id = $1
  AND timer_type = $2
  AND prompt = $3
