SELECT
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
FROM connector.mcp_servers
WHERE workspace_id = $1
ORDER BY created_at ASC, id ASC
