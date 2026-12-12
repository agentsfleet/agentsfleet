-- Earliest expiry among active unsettled attempts that `reap_expired_runs.sql` can reap.
-- $1 active status
SELECT MIN(
    CASE
      WHEN l.active_connection_id IS NULL THEN l.run_expires_at
      WHEN c.closed_at IS NOT NULL THEN statement_timestamp()
      WHEN l.durable_task_execution_deadline_at IS NOT NULL THEN l.durable_task_execution_deadline_at
      ELSE NULL
    END
)
FROM loops.runs l
LEFT JOIN runner.connections c ON c.id = l.active_connection_id
WHERE l.status = $1
  AND l.settled_at IS NULL
  AND (
    l.active_connection_id IS NULL
    OR c.closed_at IS NOT NULL
    OR l.durable_task_execution_deadline_at IS NOT NULL
  )
