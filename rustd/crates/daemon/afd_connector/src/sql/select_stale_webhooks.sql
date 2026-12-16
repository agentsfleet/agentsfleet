WITH due AS (
    SELECT id
    FROM connector.installs
    WHERE provider = $1
      AND metadata ? 'webhook_id'
      AND updated_at <= $2
    ORDER BY updated_at ASC
    LIMIT $4
    FOR UPDATE SKIP LOCKED
)
UPDATE connector.installs AS i
SET updated_at = $3
FROM due
WHERE i.id = due.id
RETURNING i.workspace_id, i.external_account_id, i.metadata->>'webhook_id' AS webhook_id
