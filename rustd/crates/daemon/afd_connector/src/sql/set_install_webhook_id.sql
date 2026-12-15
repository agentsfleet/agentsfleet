UPDATE connector.installs
SET metadata = metadata || jsonb_build_object('webhook_id', $3::text),
    updated_at = now()
WHERE workspace_id = $1
  AND provider = $2
  AND external_account_id = $4
