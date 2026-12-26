SELECT provider, metadata
FROM connector.installs
WHERE tenant_id = $1
