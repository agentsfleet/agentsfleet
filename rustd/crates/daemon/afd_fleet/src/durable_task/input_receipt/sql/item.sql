SELECT i.durable_task_id, t.generation, t.title, n.sequence, t.covered_input_sequence,
       t.status AS state, t.resource_version
FROM fleet.durable_task_items i
LEFT JOIN LATERAL (
    SELECT i2.producer, i2.actor
    FROM loops.inbox i2
    WHERE i2.id = i.turn_id AND i2.fleet_id = i.fleet_id AND i2.workspace_id = i.workspace_id
    UNION ALL
    SELECT m.producer, m.actor
    FROM loops.messages m
    WHERE m.id = i.turn_id AND m.fleet_id = i.fleet_id AND m.workspace_id = i.workspace_id
    LIMIT 1
) p ON true
LEFT JOIN fleet.durable_tasks t ON t.id = i.durable_task_id AND t.fleet_id = i.fleet_id AND t.workspace_id = i.workspace_id
LEFT JOIN fleet.durable_task_inputs n ON n.id = i.id AND n.durable_task_id = i.durable_task_id
WHERE i.id = $1 AND i.fleet_id = $2 AND i.workspace_id = $3
  AND i.turn_id = $4
  AND (p.producer IS DISTINCT FROM $5
       OR connector.slack_person_allowed(i.workspace_id, p.actor, $6, $7, $8))
