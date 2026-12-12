-- An input's apply receipt; `trg_task_inputs_refuse_receipt` refuses a second one.
UPDATE fleet.task_inputs SET operation_id = $4, payload_hash = $5, updated_at = now()
WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
RETURNING id
