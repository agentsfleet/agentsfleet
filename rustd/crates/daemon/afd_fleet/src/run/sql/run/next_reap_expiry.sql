-- Earliest expiry among all active unsettled runs (connectionless, open-connection heartbeat,
-- durable-task slice deadline, or closed/missing connection), paired with the database clock
-- at read time so `ExpiryReaper` stays run-only and idle when 0 active runs exist.
-- $1 active status
SELECT MIN(
    CASE
      WHEN l.active_connection_id IS NULL THEN l.run_expires_at
      WHEN c.closed_at IS NOT NULL OR c.id IS NULL THEN statement_timestamp()
      WHEN l.durable_task_execution_deadline_at IS NOT NULL
        THEN LEAST(c.heartbeat_expires_at, l.durable_task_execution_deadline_at)
      ELSE c.heartbeat_expires_at
    END
) AS earliest,
statement_timestamp() AS checked_at
FROM loops.runs l
LEFT JOIN runner.connections c ON c.id = l.active_connection_id
WHERE l.status = $1
  AND l.settled_at IS NULL
