WITH due AS (
    SELECT id
    FROM app.connections
    WHERE provider = $1
      AND NULLIF(metadata->>'webhook_id', '') IS NOT NULL
      AND updated_at <= $2
      AND (
          NULLIF(metadata->>'webhook_refresh_claimed_at', '') IS NULL
          OR (metadata->>'webhook_refresh_claimed_at')::timestamptz <= $3
      )
    ORDER BY NULLIF(metadata->>'webhook_refresh_claimed_at', '')::timestamptz NULLS FIRST, updated_at ASC
    LIMIT $5
    FOR UPDATE SKIP LOCKED
)
UPDATE app.connections AS i
SET metadata = jsonb_set(i.metadata, '{webhook_refresh_claimed_at}', to_jsonb($4::text), true)
FROM due
WHERE i.id = due.id
RETURNING i.tenant_id, i.external_account_id, i.metadata->>'webhook_id' AS webhook_id
