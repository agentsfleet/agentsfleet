WITH due AS (
    SELECT id, fire_at AS prior_fire_at
    FROM loops.timers
    WHERE cancelled_at IS NULL
      AND fired_at IS NULL
      AND fire_at <= statement_timestamp()
    ORDER BY fire_at ASC, id ASC
    LIMIT $1
    FOR UPDATE SKIP LOCKED
)
UPDATE loops.timers t
SET fire_at = statement_timestamp() + make_interval(secs => $2),
    updated_at = now()
FROM due
WHERE t.id = due.id
RETURNING t.id, t.workspace_id, t.fleet_id, t.thread_id, t.schedule_id,
          t.durable_task_id, t.timer_type, t.prompt, due.prior_fire_at AS fire_at,
          t.fire_at AS hold_fire_at, t.cancel_condition, t.cancel_sender_id,
          t.cron_expression, t.timezone, t.exact_timing, t.max_iterations,
          t.fired_count, t.daemon, t.created_by_run_id,
          statement_timestamp() AS claimed_at
