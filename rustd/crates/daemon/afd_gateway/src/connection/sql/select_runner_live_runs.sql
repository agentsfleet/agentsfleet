-- Reconnect/recheck only: no activity frame or ordinary scheduling pass runs this read.
-- Every run carries its activity target: its fleet and the turn it serves.
SELECT l.id AS run_id,
       CASE
         WHEN l.active_connection_id IS NULL THEN l.run_expires_at
         WHEN c.closed_at IS NULL THEN LEAST(
             c.heartbeat_expires_at,
             COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
         )
         ELSE LEAST(
             c.closed_at,
             c.heartbeat_expires_at,
             COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
         )
       END AS expires_at,
       l.fleet_id, l.turn_id, l.created_at, l.turn_created_at, s.thread_type,
       l.fencing_token, l.cancel_requested_at IS NOT NULL AS cancelled,
       l.durable_task_id IS NOT NULL AS durable_task
FROM loops.runs l
JOIN loops.threads s ON s.id = l.thread_id
LEFT JOIN runner.connections c ON c.id = l.active_connection_id
LEFT JOIN runner.connections tc ON tc.id = s.active_connection_id
WHERE l.runner_id = $1 AND l.status = $2
  AND (CASE
         WHEN l.active_connection_id IS NULL THEN l.run_expires_at
         WHEN c.closed_at IS NULL THEN LEAST(
             c.heartbeat_expires_at,
             COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
         )
         ELSE LEAST(
             c.closed_at,
             c.heartbeat_expires_at,
             COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
         )
       END) > statement_timestamp()
  AND s.last_runner_id = l.runner_id AND s.fencing_token = l.fencing_token
  AND (CASE
         WHEN s.active_connection_id IS NULL THEN s.run_expires_at
         WHEN tc.closed_at IS NULL THEN tc.heartbeat_expires_at
         ELSE LEAST(tc.closed_at, tc.heartbeat_expires_at)
       END) > statement_timestamp()
LIMIT $3
