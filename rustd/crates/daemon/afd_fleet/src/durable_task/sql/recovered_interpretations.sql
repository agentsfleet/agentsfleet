WITH sources AS (
    SELECT id, fleet_id, workspace_id, producer, request_json
    FROM loops.inbox
    WHERE id = ANY($1) AND fleet_id = $2 AND workspace_id = $3
    UNION ALL
    SELECT id, fleet_id, workspace_id, producer, request_json
    FROM loops.messages
    WHERE id = ANY($1) AND fleet_id = $2 AND workspace_id = $3
)
SELECT i.turn_id AS source_turn_id,
       p.producer AS source_producer, p.request_json::text AS source_request_json,
       i.id AS item_id, i.durable_task_id, t.generation, t.status AS state,
       n.sequence AS input_sequence, i.action,
       COALESCE(n.accepted_text, t.objective, '') AS accepted_text,
       COALESCE(n.interpretation, $4) AS interpretation,
       i.response_text
FROM sources p
JOIN fleet.durable_task_items i ON i.turn_id = p.id AND i.fleet_id = p.fleet_id AND i.workspace_id = p.workspace_id
LEFT JOIN fleet.durable_tasks t ON t.id = i.durable_task_id AND t.fleet_id = i.fleet_id AND t.workspace_id = i.workspace_id
LEFT JOIN fleet.durable_task_inputs n ON n.id = i.id AND n.durable_task_id = i.durable_task_id
ORDER BY i.turn_id, i.ordinal, i.id
