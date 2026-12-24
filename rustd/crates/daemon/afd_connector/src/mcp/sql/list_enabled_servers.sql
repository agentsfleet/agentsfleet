SELECT
    server.name AS slug,
    server.display_name,
    server.endpoint_url,
    server.auth_kind,
    server.secret_name,
    server.auth_header,
    v.manifest || jsonb_build_object('id', c.provider) AS manifest
FROM connector.mcp_servers AS server
LEFT JOIN connector.catalogue c ON c.provider = server.secret_name
LEFT JOIN connector.provider_versions v USING (provider, revision)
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
                OR (credential.meta_kind = $3 AND (v.provider IS NOT NULL OR server.secret_name = ANY($4)))
            )
      )
  )
ORDER BY server.name ASC
