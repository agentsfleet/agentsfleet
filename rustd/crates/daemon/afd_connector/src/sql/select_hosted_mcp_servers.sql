SELECT name, endpoint_url
FROM connector.mcp_servers
WHERE workspace_id = $1
  AND secret_name = name
