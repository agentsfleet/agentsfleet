SELECT external_account_id
FROM connector.installs
WHERE workspace_id = $1
  AND provider = $2
LIMIT 1
