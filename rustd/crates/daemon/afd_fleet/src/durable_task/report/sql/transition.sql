-- Cancels any active wait, advances task state and generations, and retires superseded
-- never-issued continuations in one statement (`M265_002` F3).
WITH moved AS (
    UPDATE fleet.durable_tasks
    SET status = $2,
        generation = generation + 1,
        stop_generation = stop_generation + 1,
        resource_version = resource_version + 1,
        terminal_at = CASE WHEN $3 THEN clock_timestamp() ELSE terminal_at END,
        checkpoint_cleanup_at = clock_timestamp(),
        wait_cancelled_at = CASE
            WHEN wait_sequence IS NOT NULL AND wait_cancelled_at IS NULL THEN clock_timestamp()
            ELSE wait_cancelled_at
        END,
        wait_updated_at = CASE
            WHEN wait_sequence IS NOT NULL AND wait_cancelled_at IS NULL THEN now()
            ELSE wait_updated_at
        END,
        updated_at = now()
    WHERE id = $1
    RETURNING id, fleet_id, workspace_id, generation
)
UPDATE thread.turns a
SET settled_at = clock_timestamp(), updated_at = now()
FROM moved t
WHERE a.durable_task_id = t.id
  AND a.thread_id = t.fleet_id
  AND a.workspace_id = t.workspace_id
  AND a.settled_at IS NULL
  AND a.producer = $4
  AND a.durable_task_generation IS DISTINCT FROM t.generation
  AND NOT EXISTS (
      SELECT 1 FROM thread.runs l
      WHERE l.fleet_id = a.thread_id AND l.turn_id = a.id
  )
