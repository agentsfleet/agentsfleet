-- Sweeps a bounded batch of overdue non-terminal durable tasks to `exhausted` (`M266_001` §4).
-- $1 limit · $2 exhausted status
WITH due AS (
    SELECT id
    FROM fleet.durable_tasks
    WHERE terminal_at IS NULL
      AND expires_at <= statement_timestamp()
    ORDER BY expires_at ASC, id ASC
    LIMIT $1
    FOR UPDATE SKIP LOCKED
)
UPDATE fleet.durable_tasks t
SET status = $2,
    terminal_at = clock_timestamp(),
    generation = t.generation + 1,
    stop_generation = t.stop_generation + 1,
    resource_version = t.resource_version + 1,
    wait_cancelled_at = CASE
        WHEN t.wait_sequence IS NOT NULL AND t.wait_cancelled_at IS NULL THEN clock_timestamp()
        ELSE t.wait_cancelled_at
    END,
    wait_updated_at = CASE
        WHEN t.wait_sequence IS NOT NULL AND t.wait_cancelled_at IS NULL THEN now()
        ELSE t.wait_updated_at
    END,
    checkpoint_cleanup_at = CASE
        WHEN t.checkpoint_sequence IS NOT NULL THEN clock_timestamp()
        ELSE t.checkpoint_cleanup_at
    END,
    updated_at = clock_timestamp()
FROM due
WHERE t.id = due.id
RETURNING t.id, t.fleet_id, t.workspace_id, t.resource_version
