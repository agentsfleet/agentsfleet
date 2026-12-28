WITH locked AS MATERIALIZED (
    SELECT l.id, l.runner_id, l.thread_id, l.active_connection_id,
           l.tenant_id, l.fleet_id, l.workspace_id, l.turn_id, l.created_at,
           l.posture, l.provider, l.model, l.status,
           l.fencing_token, l.cancel_requested_at, l.durable_task_id,
           l.run_expires_at, l.durable_task_execution_deadline_at
    FROM loops.runs l
    WHERE l.id = $1 AND l.runner_id = $2
    FOR NO KEY UPDATE OF l
), instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM locked
    LIMIT 1
)
SELECT l.thread_id, COALESCE(s.thread_type, '') AS thread_type,
       l.tenant_id, l.fleet_id,
       l.workspace_id, l.posture, l.provider, l.model, l.status,
       l.fencing_token AS run_fence,
       COALESCE(s.fencing_token, l.fencing_token) AS live_fence,
       s.active_run_id AS live_attempt_id,
       l.cancel_requested_at IS NOT NULL AS cancelled,
       l.durable_task_id IS NOT NULL AS is_durable_task,
       r.connection_id AS host_connection_id,
       (r.degraded_reason IS NULL
        AND CASE
              WHEN l.active_connection_id IS NULL THEN LEAST(
                  l.run_expires_at,
                  COALESCE(s.run_expires_at, l.run_expires_at)
              )
              WHEN c.closed_at IS NULL THEN LEAST(
                  c.heartbeat_expires_at,
                  COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
              )
              ELSE LEAST(
                  c.closed_at,
                  c.heartbeat_expires_at,
                  COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
              )
            END > i.checked_at) AS heartbeat_live,
       (SELECT rev.number FROM model.revision rev WHERE rev.id = 1) AS catalogue_version,
       LEAST(
           i.checked_at,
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
           END
       ) AS slice_checked_at,
       l.created_at AS started_at,
       f.name AS fleet_name,
       l.turn_id,
       (EXISTS (SELECT 1 FROM loops.active_turns e WHERE e.id = l.turn_id AND e.fleet_id = l.fleet_id)
        OR EXISTS (SELECT 1 FROM loops.done_turns e WHERE e.id = l.turn_id AND e.fleet_id = l.fleet_id)) AS turn_exists
FROM locked l
CROSS JOIN instant i
JOIN runner.runners r ON r.id = l.runner_id
LEFT JOIN loops.threads s ON s.id = l.thread_id
LEFT JOIN runner.connections c ON c.id = l.active_connection_id
LEFT JOIN fleet.fleets f ON f.id = l.fleet_id AND f.workspace_id = l.workspace_id
