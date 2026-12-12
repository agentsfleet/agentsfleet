-- Post-reservation clock proof: the fleet, thread and run rows
-- are already share-locked in this transaction; verify neither deadline lapsed
-- while waiting on a competing web-call counter lock.
--
-- $1 run · $2 runner · $3 active run status · $4 thread row · $5 fence
WITH instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
)
SELECT EXISTS (
    SELECT 1
    FROM loops.runs l
    JOIN loops.threads t ON t.id = $4
    LEFT JOIN runner.connections lc ON lc.id = l.active_connection_id
    LEFT JOIN runner.connections tc ON tc.id = t.active_connection_id
    CROSS JOIN instant i
    WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $3
      AND l.fencing_token = $5
      AND (CASE
             WHEN l.active_connection_id IS NULL THEN l.run_expires_at
             WHEN lc.closed_at IS NULL THEN LEAST(
                 lc.heartbeat_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, lc.heartbeat_expires_at)
             )
             ELSE LEAST(
                 lc.closed_at,
                 lc.heartbeat_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, lc.heartbeat_expires_at)
             )
           END) > i.checked_at
      AND t.last_runner_id = $2 AND t.fencing_token = $5
      AND (CASE
             WHEN t.active_connection_id IS NULL THEN t.run_expires_at
             WHEN tc.closed_at IS NULL THEN tc.heartbeat_expires_at
             ELSE LEAST(tc.closed_at, tc.heartbeat_expires_at)
           END) > i.checked_at
)
