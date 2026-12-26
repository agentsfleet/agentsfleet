SELECT key_name
  FROM vault.tenant_secrets
 WHERE tenant_id = $1 AND meta_kind = $2
 ORDER BY key_name
