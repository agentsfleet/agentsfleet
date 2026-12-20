SELECT key_name, meta_host
  FROM vault.secrets
 WHERE workspace_id = $1 AND meta_host IS NOT NULL AND meta_host = ANY($2::text[])
 ORDER BY meta_host ASC
