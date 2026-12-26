INSERT INTO app.mcp_servers
  (id, tenant_id, name, display_name, endpoint_url, auth_kind, secret_name, enabled,
   probe_status, resource_version, created_at, updated_at)
VALUES ($1, $2, $3, $4, $5, 'bearer_secret', $3, TRUE, '{"tool_count":0}'::jsonb, 1, $6, $6)
ON CONFLICT (tenant_id, name) DO UPDATE
SET updated_at = EXCLUDED.updated_at,
    probe_status = jsonb_build_object('tool_count', COALESCE((app.mcp_servers.probe_status->>'tool_count')::integer, 0)),
    resource_version = app.mcp_servers.resource_version + 1
WHERE app.mcp_servers.endpoint_url = EXCLUDED.endpoint_url
  AND app.mcp_servers.auth_kind = EXCLUDED.auth_kind
  AND app.mcp_servers.secret_name = EXCLUDED.secret_name
