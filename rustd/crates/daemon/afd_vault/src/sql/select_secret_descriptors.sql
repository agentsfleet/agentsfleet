SELECT key_name, meta_kind, meta_provider, meta_base_url, meta_has_key, meta_host, meta_shape
  FROM vault.secrets
 WHERE workspace_id = $1 AND key_name = ANY($2::text[])
