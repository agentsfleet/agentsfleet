SELECT key_name
  FROM vault.secrets
 WHERE workspace_id = $1 AND meta_host = $2
