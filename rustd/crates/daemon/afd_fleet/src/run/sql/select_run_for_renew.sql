SELECT tenant_id, fleet_id,
       workspace_id, posture, provider, model, status,
       cancel_requested_at IS NOT NULL AS cancelled,
       durable_task_id IS NOT NULL AS is_durable_task,
       (SELECT c.number FROM model.revision c WHERE c.id = 1) AS catalogue_version
FROM thread.runs WHERE id = $1 AND runner_id = $2
