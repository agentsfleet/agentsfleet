SELECT l.lane_id AS lane_id, l.fleet_id AS fleet_id, l.workspace_id AS workspace_id,
       l.tenant_id AS tenant_id, l.model AS model, e.id AS turn_id,
       l.fencing_token AS fence, COALESCE(a.fencing_token, l.fencing_token) AS live_seq,
       e.actor,
       CASE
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
       END AS run_expires_at
FROM exec.attempts l
JOIN LATERAL (
    SELECT id, actor FROM (
        SELECT id, actor FROM exec.inbox WHERE id = l.turn_id AND fleet_id = l.fleet_id
        UNION ALL
        SELECT id, actor FROM exec.messages WHERE id = l.turn_id AND fleet_id = l.fleet_id
    ) found
    LIMIT 1
) e ON true
LEFT JOIN exec.lanes a ON a.id = l.lane_id
LEFT JOIN runner.connections c ON c.id = l.active_conn_id
WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $3
