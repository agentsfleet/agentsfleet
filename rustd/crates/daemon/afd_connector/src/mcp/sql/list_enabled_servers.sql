SELECT
    server.name AS slug,
    server.display_name,
    server.endpoint_url,
    server.auth_kind,
    server.secret_name,
    server.auth_header
FROM connector.mcp_servers AS server
WHERE server.workspace_id = $1
  AND server.enabled = TRUE
  AND (
      server.secret_name IS NULL
      OR EXISTS (
          SELECT 1 FROM vault.secrets AS credential
          WHERE credential.workspace_id = server.workspace_id
            AND credential.key_name = server.secret_name
            AND (
                credential.meta_kind = $2
                OR (credential.meta_kind = $3 AND server.secret_name = ANY($4))
            )
      )
  )
ORDER BY server.name ASC
