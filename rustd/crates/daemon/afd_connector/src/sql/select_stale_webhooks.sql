SELECT workspace_id, external_account_id, metadata->>'webhook_id' AS webhook_id
FROM connector.installs
WHERE provider = $1
  AND metadata ? 'webhook_id'
  AND updated_at <= $2
ORDER BY updated_at ASC
