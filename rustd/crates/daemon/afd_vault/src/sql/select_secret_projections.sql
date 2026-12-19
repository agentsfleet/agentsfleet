SELECT key_name, created_at, meta_kind, meta_provider, meta_base_url, meta_host, meta_shape
  FROM vault.secrets
 WHERE workspace_id = $1
 ORDER BY key_name ASC
