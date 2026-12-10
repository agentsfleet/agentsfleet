INSERT INTO connector.mcp_servers (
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
) VALUES (
    $1, $2, $3, $4, $5, $6, $7, $8, $9, 0, NULL, NULL, 1, $10, $10
)
RETURNING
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
