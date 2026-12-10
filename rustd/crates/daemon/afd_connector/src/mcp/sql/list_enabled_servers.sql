SELECT
    slug,
    display_name,
    endpoint_url,
    auth_kind,
    secret_name,
    auth_header
FROM connector.mcp_servers
WHERE workspace_id = $1
  AND enabled = TRUE
ORDER BY slug ASC
