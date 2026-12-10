INSERT INTO connector.mcp_servers
  (id, workspace_id, slug, display_name, endpoint_url, auth_kind, secret_name, enabled,
   cached_tool_count, resource_version, created_at, updated_at)
VALUES ($1, $2, $3, $4, $5, 'bearer_secret', $3, FALSE, 0, 1, $6, $6)
ON CONFLICT (workspace_id, slug) DO UPDATE
SET updated_at = EXCLUDED.updated_at, last_probe_error = NULL, last_probed_at = NULL,
    resource_version = connector.mcp_servers.resource_version + 1
WHERE connector.mcp_servers.endpoint_url = EXCLUDED.endpoint_url
  AND connector.mcp_servers.secret_name = EXCLUDED.secret_name
