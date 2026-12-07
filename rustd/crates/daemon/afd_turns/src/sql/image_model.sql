SELECT tenant_id, tenant_model_id
FROM fleet.fleets
WHERE id = $1 AND workspace_id = $2
