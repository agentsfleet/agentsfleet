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
            END > clock_timestamp()) AS heartbeat_live,
       (SELECT rev.number FROM model.revision rev WHERE rev.id = 1) AS catalogue_version
FROM loops.runs l
JOIN runner.runners r ON r.id = l.runner_id
LEFT JOIN loops.threads s ON s.id = l.thread_id
LEFT JOIN runner.connections c ON c.id = l.active_connection_id
WHERE l.id = $1 AND l.runner_id = $2
FOR SHARE OF l
