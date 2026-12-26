SELECT external_account_id FROM app.connections
WHERE provider = $1 AND external_account_id = $2 AND tenant_id = $3
FOR SHARE
