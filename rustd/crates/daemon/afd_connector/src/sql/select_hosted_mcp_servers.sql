SELECT server.name
FROM connector.mcp_servers AS server
JOIN connector.apps AS app
  ON app.provider = server.name AND app.manifest->>'resource' = server.endpoint_url
WHERE server.workspace_id = $1
  AND server.secret_name = server.name
