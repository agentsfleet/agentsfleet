INSERT INTO connector.installs (id, provider, external_account_id, workspace_id, created_at, updated_at)
VALUES ($1, $2, $3, $4, now(), now())
ON CONFLICT (provider, external_account_id) DO UPDATE SET
    updated_at = now()
WHERE connector.installs.workspace_id = EXCLUDED.workspace_id
