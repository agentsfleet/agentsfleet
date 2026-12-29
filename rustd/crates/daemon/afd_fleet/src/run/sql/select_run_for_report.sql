SELECT l.thread_id, s.thread_type, s.parent_thread_id,
       l.fleet_id, l.workspace_id,
       l.tenant_id, l.turn_id, e.actor, e.addressed, l.posture, l.provider,
       l.model, l.fencing_token, l.created_at, l.turn_created_at,
       l.durable_task_id IS NOT NULL AS durable_task,
       (SELECT c.number FROM model.revision c WHERE c.id = 1) AS catalogue_version
FROM loops.runs l
JOIN loops.threads s ON s.id = l.thread_id
JOIN LATERAL (
    SELECT actor, addressed FROM (
        SELECT actor, producer IN ('steer', 'question_answer') AND request_json ? 'reply_to_fleet_id' AS addressed
        FROM loops.active_turns WHERE id = l.turn_id AND fleet_id = l.fleet_id
        UNION ALL
        SELECT actor, producer IN ('steer', 'question_answer') AND request_json ? 'reply_to_fleet_id' AS addressed
        FROM loops.done_turns WHERE id = l.turn_id AND fleet_id = l.fleet_id
    ) found
    LIMIT 1
) e ON true
WHERE l.id = $1 AND l.runner_id = $2
