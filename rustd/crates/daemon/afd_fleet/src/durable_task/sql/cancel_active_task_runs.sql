-- Marks active runs of a paused, cancelled, or expired durable task for immediate cancellation.
-- $1 durable_task_id · $2 fleet_id · $3 active run status
UPDATE exec.attempts
SET cancel_requested_at = COALESCE(cancel_requested_at, statement_timestamp()),
    updated_at = now()
WHERE durable_task_id = $1
  AND fleet_id = $2
  AND status = $3
  AND cancel_requested_at IS NULL
RETURNING id, runner_id
