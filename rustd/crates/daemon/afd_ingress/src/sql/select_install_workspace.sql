SELECT tenant_id
FROM app.connections
WHERE provider = $1 AND external_account_id = $2
