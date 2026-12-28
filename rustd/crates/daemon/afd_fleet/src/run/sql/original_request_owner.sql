WITH owned AS MATERIALIZED (
  SELECT l.created_at,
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
         END AS effective_expires_at,
         l.tenant_id, l.workspace_id, l.fleet_id, l.turn_id,
         l.durable_task_id IS NOT NULL AS has_durable_task
  FROM loops.runs l
  LEFT JOIN runner.connections c ON c.id = l.active_connection_id
  WHERE l.id = $1 AND l.runner_id = $2
    AND (EXISTS (SELECT 1 FROM loops.active_turns e WHERE e.id = l.turn_id AND e.fleet_id = l.fleet_id)
         OR EXISTS (SELECT 1 FROM loops.done_turns e WHERE e.id = l.turn_id AND e.fleet_id = l.fleet_id))
  FOR NO KEY UPDATE OF l
), instant AS MATERIALIZED (
  SELECT clock_timestamp() AS checked_at FROM (SELECT count(*) FROM owned) locked
)
SELECT 0::bigint AS runtime_seq, LEAST(i.checked_at, o.effective_expires_at) AS checked_at,
       o.created_at AS started_at, 0::bigint AS d_ms, o.tenant_id,
       o.workspace_id, o.fleet_id, f.name AS fleet_name, o.turn_id, o.has_durable_task
FROM owned o
CROSS JOIN instant i
LEFT JOIN fleet.fleets f ON f.id = o.fleet_id AND f.workspace_id = o.workspace_id
