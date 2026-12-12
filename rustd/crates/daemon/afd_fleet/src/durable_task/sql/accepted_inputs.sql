SELECT i.turn_id AS source_turn_id, i.id AS item_id,
       t.id AS durable_task_id, t.generation, n.sequence, i.action,
       n.instruction AS accepted_text, n.parsed_intent AS interpretation,
       n.sequence <= t.covered_input_sequence AS applied,
       i.response_text
FROM fleet.tasks t
LEFT JOIN runner.checkpoints c ON c.id = t.checkpoint_id AND c.durable_task_id = t.id
JOIN fleet.task_inputs n ON n.durable_task_id = t.id AND n.fleet_id = t.fleet_id AND n.workspace_id = t.workspace_id
JOIN fleet.task_items i ON i.id = n.id AND i.fleet_id = n.fleet_id AND i.workspace_id = n.workspace_id
WHERE t.id = $1 AND t.fleet_id = $2 AND t.workspace_id = $3
  AND n.sequence > COALESCE($5::bigint, (c.task_state->>'covered_input_sequence')::bigint, 0)
ORDER BY n.sequence LIMIT $4
