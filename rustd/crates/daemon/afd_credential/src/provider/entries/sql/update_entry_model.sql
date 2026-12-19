WITH updated AS (
    UPDATE model.tenant_models
       SET model_name = $3, updated_at = now()
     WHERE id = $1 AND tenant_id = $2
    RETURNING id, model_name, secret_id, workspace_id, created_at
)
SELECT u.id, u.model_name, COALESCE(s.key_name, '') AS secret_ref, u.workspace_id, u.created_at
  FROM updated u
  LEFT JOIN vault.secrets s ON s.id = u.secret_id AND s.workspace_id = u.workspace_id
