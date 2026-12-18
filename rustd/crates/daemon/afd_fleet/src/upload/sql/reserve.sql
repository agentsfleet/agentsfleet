WITH receipt AS (
    INSERT INTO loops.replay_receipts (scope, operation_id, request_digest, resource_id, created_at)
    VALUES ($1, $2, $3, $4, now())
    ON CONFLICT (scope, operation_id) DO NOTHING
    RETURNING resource_id
),
inserted AS (
    INSERT INTO fleet.uploads (
        id, workspace_id, fleet_id, name, media_type, size_bytes, sha256,
        bucket_reference, stored_at, created_at, updated_at
    )
    SELECT receipt.resource_id, $5, $6, $7, $8, $9, $10, $11, NULL, now(), now()
    FROM receipt
    RETURNING id
)
SELECT id FROM inserted
