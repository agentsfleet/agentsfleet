SELECT /* peer exchange */ l.thread_id AS thread_id, l.fleet_id AS fleet_id, l.workspace_id AS workspace_id,
       l.tenant_id AS tenant_id, l.model AS model, e.id AS turn_id,
       l.fencing_token AS fence, COALESCE(a.fencing_token, l.fencing_token) AS live_seq,
       e.actor,
       f.name AS fleet_name,
       f.status AS fleet_status,
       e.reply_provider,
       e.reply_address,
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
       END AS run_expires_at
FROM loops.runs l
JOIN fleet.fleets f ON f.id = l.fleet_id
JOIN LATERAL (
    SELECT id, actor, reply_provider, reply_address, request_json FROM (
        SELECT id, actor, reply_provider, reply_address, request_json
          FROM loops.active_turns WHERE id = l.turn_id AND fleet_id = l.fleet_id
        UNION ALL
        SELECT id, actor, reply_provider, reply_address, request_json
          FROM loops.done_turns WHERE id = l.turn_id AND fleet_id = l.fleet_id
    ) found
    LIMIT 1
) e ON true
LEFT JOIN loops.threads a ON a.id = l.thread_id
LEFT JOIN runner.connections c ON c.id = l.active_connection_id
WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $3
