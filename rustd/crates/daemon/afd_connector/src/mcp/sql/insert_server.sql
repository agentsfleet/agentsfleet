INSERT INTO connector.mcp_servers (
    id,
    workspace_id,
    name,
    display_name,
    endpoint_url,
    auth_kind,
    secret_name,
    auth_header,
    enabled,
    probe_status,
    version,
    created_at,
    updated_at
) VALUES (
    $1, $2, $3, $4, $5, $6, $7, $8, $9, '{"tool_count":0}'::jsonb, 1, $10, $10
)
RETURNING
    id,
    workspace_id,
    name AS slug,
    display_name,
    endpoint_url,
    auth_kind,
    secret_name,
    auth_header,
    enabled,
    COALESCE((probe_status->>'tool_count')::integer, 0) AS cached_tool_count,
    (probe_status->>'probed_at')::timestamptz AS last_probed_at,
    probe_status->>'error' AS last_probe_error,
    version AS resource_version,
    created_at,
    updated_at
