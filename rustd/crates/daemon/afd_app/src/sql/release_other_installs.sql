DELETE FROM app.connections
WHERE provider = $1 AND tenant_id = $2 AND external_account_id <> $3
