UPDATE fleet.tasks
SET wait_cancelled_at = clock_timestamp(),
    wait_state = jsonb_set(wait_state, '{updated_at}', to_jsonb(now())),
    updated_at = now()
WHERE id = $1 AND wait_head IS NOT NULL AND wait_cancelled_at IS NULL
