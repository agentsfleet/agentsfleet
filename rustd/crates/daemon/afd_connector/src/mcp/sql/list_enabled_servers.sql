SELECT
    name AS slug,
    display_name,
    endpoint_url,
    auth_kind,
    secret_name,
    auth_header
FROM connector.mcp_servers AS server
WHERE workspace_id = $1
  AND enabled = TRUE
  AND (secret_name IS NULL OR EXISTS (
      SELECT 1 FROM vault.secrets AS credential
      WHERE credential.workspace_id = server.workspace_id
        AND credential.key_name = server.secret_name
        AND credential.meta_kind = 'custom_secret'
  ))
ORDER BY name ASC
