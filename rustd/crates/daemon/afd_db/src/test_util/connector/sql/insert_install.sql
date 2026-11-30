INSERT INTO connector.installs
  (id, provider, external_account_id, workspace_id, created_at, updated_at)
VALUES ($1, $2, $3, $4, coalesce($5::timestamptz, now()),
        coalesce($5::timestamptz, now()))
