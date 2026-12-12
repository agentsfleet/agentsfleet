-- Arms the task's next wait. A live wait is never replaced: the owning transition cancels it
-- first, so finding one answers no row and fails the transition.
UPDATE fleet.tasks
SET wait_head = $2,
    wait_state = jsonb_build_object(
        'sequence', COALESCE((wait_state->>'sequence')::bigint, 0) + 1,
        'checks', $3::jsonb,
        'updated_at', now()::timestamptz(3)
    ),
    wait_cancelled_at = NULL,
    updated_at = now()
WHERE id = $1 AND (wait_head IS NULL OR wait_cancelled_at IS NOT NULL)
RETURNING (wait_state->>'sequence')::bigint AS wait_sequence
