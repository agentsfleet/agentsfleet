SELECT server.name
FROM app.mcp_servers AS server
JOIN app.catalog AS app
  ON app.provider = server.name AND app.manifest->>'resource' = server.endpoint_url
WHERE server.tenant_id = $1
  AND server.secret_name = server.name
