UPDATE connector.mcp_servers
SET
    probe_status = CASE
        WHEN $11::BOOLEAN OR (endpoint_url, auth_kind, secret_name, auth_header) IS DISTINCT FROM ($4, $5, $6, $7)
        THEN '{"tool_count":0}'::jsonb
        ELSE probe_status
    END,
    display_name = $3,
    endpoint_url = $4,
    auth_kind    = $5,
    secret_name  = $6,
    auth_header  = $7,
    enabled      = $8,
    resource_version = resource_version + 1,
    updated_at   = $9
WHERE id = $1
  AND tenant_id = $2
  AND ($10::BIGINT IS NULL OR resource_version = $10)
RETURNING
    id,
    tenant_id,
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
    resource_version,
    created_at,
    updated_at
