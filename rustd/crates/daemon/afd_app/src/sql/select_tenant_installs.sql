SELECT provider, metadata
FROM app.connections
WHERE tenant_id = $1
