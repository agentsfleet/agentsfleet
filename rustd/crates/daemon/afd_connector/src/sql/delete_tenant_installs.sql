DELETE FROM connector.installs
WHERE provider = $1 AND tenant_id = $2
