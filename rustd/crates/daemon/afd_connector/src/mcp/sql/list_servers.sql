SELECT
    id,
    workspace_id,
    slug,
    display_name,
    endpoint_url,
    auth_kind,
    secret_name,
    auth_header,
    enabled,
    cached_tool_count,
    last_probed_at,
    last_probe_error,
    resource_version,
    created_at,
    updated_at
FROM connector.mcp_servers
WHERE workspace_id = $1
ORDER BY created_at ASC, id ASC
