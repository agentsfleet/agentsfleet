SELECT s.id
  FROM model.tenant_models e
  JOIN vault.secrets s ON s.id = e.secret_id AND s.workspace_id = e.workspace_id
 WHERE e.tenant_id = $1 AND e.id = $2
   FOR SHARE OF s
