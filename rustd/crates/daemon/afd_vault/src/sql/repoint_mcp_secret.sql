UPDATE connector.mcp_servers
   SET secret_name = $3, updated_at = now()
 WHERE workspace_id = $1 AND secret_name = $2
