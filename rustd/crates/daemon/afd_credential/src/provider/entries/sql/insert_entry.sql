WITH inserted AS (
    INSERT INTO model.tenant_models
        (id, tenant_id, model_name, secret_id, workspace_id, selected, created_at, updated_at)
    VALUES ($1, $2, $3, $4, $5, false, now(), now())
    ON CONFLICT (tenant_id, workspace_id, model_name, secret_id) DO NOTHING
    RETURNING id, model_name, secret_id, workspace_id, created_at
)
SELECT i.id, i.model_name, s.key_name AS secret_ref, i.workspace_id, i.created_at
  FROM inserted i
  JOIN vault.secrets s ON s.id = i.secret_id
