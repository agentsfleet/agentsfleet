-- Cancels the live wait on this exact head and makes the task ready at its next generation, as
-- an accepted input does; no row when the wait moved, was cancelled, or the task left the
-- states that hear it.
UPDATE fleet.durable_tasks SET wait_cancelled_at = clock_timestamp(), wait_updated_at = now(),
    status = $3, generation = generation + 1, stop_generation = stop_generation + 1,
    resource_version = resource_version + 1, updated_at = clock_timestamp()
WHERE id = $1 AND wait_expected_head = $2 AND status = ANY($4)
  AND wait_sequence IS NOT NULL AND wait_cancelled_at IS NULL
RETURNING generation, resource_version
