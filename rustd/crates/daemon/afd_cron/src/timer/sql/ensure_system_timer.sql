INSERT INTO thread.timers (
    id, timer_type, prompt, fire_at, cancel_condition,
    exact_timing, fired_count, daemon, created_at, updated_at
)
VALUES (
    $1, $2, '', $3, $4,
    true, 0, true, statement_timestamp(), statement_timestamp()
)
ON CONFLICT (timer_type)
    WHERE workspace_id IS NULL AND cancelled_at IS NULL AND fired_at IS NULL
DO UPDATE SET
    fire_at = LEAST(thread.timers.fire_at, EXCLUDED.fire_at),
    updated_at = statement_timestamp()
