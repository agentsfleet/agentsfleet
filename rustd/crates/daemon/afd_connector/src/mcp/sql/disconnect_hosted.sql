DELETE FROM connector.mcp_servers
WHERE tenant_id = $1 AND secret_name = $2 AND endpoint_url = $3
