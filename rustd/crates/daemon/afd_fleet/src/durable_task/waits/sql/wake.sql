-- Cancels the live wait on this exact head and makes the task ready at its next generation, as
-- an accepted input does; no row when the wait moved, was cancelled, or the task left the
-- states that hear it.
UPDATE fleet.tasks
SET wait_cancelled_at = clock_timestamp(),
    wait_state = jsonb_set(wait_state, '{updated_at}', to_jsonb(now()::timestamptz(3))),
    status = $3, generation = generation + 1, stop_generation = stop_generation + 1,
    resource_version = resource_version + 1, updated_at = clock_timestamp()
WHERE id = $1 AND wait_head = $2 AND status = ANY($4)
  AND wait_head IS NOT NULL AND wait_cancelled_at IS NULL
RETURNING generation, resource_version
