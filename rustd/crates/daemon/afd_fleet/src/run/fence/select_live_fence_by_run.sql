SELECT l.fleet_id, l.fencing_token AS own, a.fencing_token AS live_seq,
       (a.active_attempt_id IS NULL OR a.active_attempt_id = l.id) AS attempt_matches
FROM exec.attempts l
JOIN exec.lanes a ON a.id = l.lane_id
LEFT JOIN runner.connections c ON c.id = l.active_conn_id
WHERE l.id = $1 AND l.runner_id = $2
  AND l.status = $3
  AND (CASE
         WHEN l.active_conn_id IS NULL THEN l.run_expires_at
         WHEN c.closed_at IS NULL THEN LEAST(
             c.lease_expires_at,
             COALESCE(l.durable_task_execution_deadline_at, c.lease_expires_at)
         )
         ELSE LEAST(
             c.closed_at,
             c.lease_expires_at,
             COALESCE(l.durable_task_execution_deadline_at, c.lease_expires_at)
         )
       END) > statement_timestamp()
LIMIT 1
