SELECT e.id, e.model_name, COALESCE(s.key_name, '') AS secret_ref, e.workspace_id, e.created_at
  FROM model.tenant_models e
  LEFT JOIN vault.secrets s ON s.id = e.secret_id AND s.workspace_id = e.workspace_id
 WHERE e.tenant_id = $1
 ORDER BY e.created_at DESC, e.id DESC
 LIMIT $2
