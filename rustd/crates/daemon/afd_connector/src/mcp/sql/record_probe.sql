UPDATE connector.mcp_servers
SET
    cached_tool_count = COALESCE($3, cached_tool_count),
    last_probed_at    = $4,
    last_probe_error  = $5,
    updated_at        = $4
WHERE id = $1
  AND workspace_id = $2
  AND resource_version = $6
