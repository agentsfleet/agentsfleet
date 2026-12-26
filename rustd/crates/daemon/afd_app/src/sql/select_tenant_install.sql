SELECT external_account_id, metadata
FROM app.connections
WHERE tenant_id = $1 AND provider = $2
LIMIT 1
