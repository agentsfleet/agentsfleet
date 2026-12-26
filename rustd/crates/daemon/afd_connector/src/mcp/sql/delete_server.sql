DELETE FROM connector.mcp_servers
WHERE id = $1
  AND tenant_id = $2
RETURNING name AS slug, secret_name, endpoint_url
