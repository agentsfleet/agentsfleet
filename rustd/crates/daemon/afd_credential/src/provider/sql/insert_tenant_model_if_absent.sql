INSERT INTO model.tenant_models
    (id, tenant_id, model_name, secret_id, workspace_id, selected, created_at, updated_at)
VALUES ($1, $2, $3, $4, $5, false, now(), now())
ON CONFLICT (tenant_id, workspace_id, model_name, secret_id) DO NOTHING
