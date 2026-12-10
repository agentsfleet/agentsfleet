DELETE FROM connector.mcp_servers
WHERE id = $1
  AND workspace_id = $2
