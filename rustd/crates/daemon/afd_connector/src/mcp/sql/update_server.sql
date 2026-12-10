UPDATE connector.mcp_servers
SET
    display_name     = $3,
    endpoint_url     = $4,
    auth_kind        = $5,
    secret_name      = $6,
    auth_header      = $7,
    enabled          = $8,
    resource_version = resource_version + 1,
    updated_at       = $9
WHERE id = $1
  AND workspace_id = $2
  AND ($10::BIGINT IS NULL OR resource_version = $10)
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
