SELECT provider, metadata
FROM connector.installs
WHERE workspace_id = $1
