DELETE FROM connector.mcp_servers
WHERE id = $1
  AND workspace_id = $2
RETURNING slug, secret_name, endpoint_url
