DELETE FROM app.connections
WHERE provider = $1 AND tenant_id = $2
