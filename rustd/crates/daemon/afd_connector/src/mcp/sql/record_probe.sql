UPDATE connector.mcp_servers
SET
    probe_status = jsonb_build_object(
        'tool_count', COALESCE($3::integer, COALESCE((probe_status->>'tool_count')::integer, 0)),
        'probed_at', $4::timestamptz(3),
        'error', $5::text
    ),
    updated_at = $4
WHERE id = $1
  AND workspace_id = $2
  AND resource_version = $6
