UPDATE connector.mcp_servers
SET
    (cached_tool_count, last_probed_at, last_probe_error) = (
        SELECT CASE WHEN changed THEN 0 ELSE cached_tool_count END,
               CASE WHEN changed THEN NULL ELSE last_probed_at END,
               CASE WHEN changed THEN NULL ELSE last_probe_error END
        FROM (SELECT (endpoint_url, auth_kind, secret_name, auth_header)
                     IS DISTINCT FROM ($4, $5, $6, $7) AS changed) AS config
    ),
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
