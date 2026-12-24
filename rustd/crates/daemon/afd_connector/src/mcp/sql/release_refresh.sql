-- A delayed caller cannot release a subsequent owner's lease.
UPDATE connector.mcp_servers
SET refresh_expires_at = NULL
WHERE workspace_id = $1 AND name = $2 AND refresh_expires_at = $3
