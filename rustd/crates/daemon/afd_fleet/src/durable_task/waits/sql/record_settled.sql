-- Records an observed settled check snapshot on `target.head` with `wait_cancelled_at`
-- stamped immediately so the task stays out of `idx_tasks_live_wait_head` while preserving
-- its settlement edge for the next run's `same_settlement` check.
UPDATE fleet.tasks
SET wait_head = $2,
    wait_state = jsonb_build_object(
        'sequence', COALESCE((wait_state->>'sequence')::bigint, 0) + 1,
        'checks', $3::jsonb,
        'updated_at', now()::timestamptz(3)
    ),
    wait_cancelled_at = clock_timestamp(),
    updated_at = now()
WHERE id = $1
