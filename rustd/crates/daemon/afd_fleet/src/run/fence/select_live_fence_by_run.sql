SELECT l.fleet_id, f.workspace_id, f.memory_reads_workspace, f.memory_publishes_workspace,
       l.fencing_token AS own, a.fencing_token AS live_seq,
       (a.active_run_id IS NULL OR a.active_run_id = l.id) AS attempt_matches
FROM loops.runs l
JOIN loops.threads a ON a.id = l.thread_id
JOIN fleet.fleets f ON f.id = l.fleet_id
LEFT JOIN runner.connections c ON c.id = l.active_connection_id
WHERE l.id = $1 AND l.runner_id = $2
  AND l.status = $3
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
LIMIT 1
