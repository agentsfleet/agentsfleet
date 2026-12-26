-- Only an app reached over a server lists a resource. Custom servers reference
-- their own inline `mcp_token` row in `vault.tenant_secrets`.
SELECT
    server.name AS slug,
    server.display_name,
    server.endpoint_url,
    server.auth_kind,
    server.secret_name,
    server.auth_header,
    app.manifest AS app
FROM connector.mcp_servers AS server
LEFT JOIN connector.apps AS app
  ON app.provider = server.secret_name AND app.manifest ? 'resource'
WHERE server.tenant_id = $1
  AND server.enabled = TRUE
  AND (
      server.secret_name IS NULL
      OR EXISTS (
          SELECT 1 FROM vault.tenant_secrets AS credential
          WHERE credential.tenant_id = server.tenant_id
            AND credential.key_name = server.secret_name
            AND (
                credential.meta_kind = $2
                OR (credential.meta_kind = $3 AND app.provider IS NOT NULL)
            )
      )
  )
ORDER BY server.name ASC
