INSERT INTO runner.checkpoint_purges (
    checkpoint_object_id, workspace_id, bucket_reference,
    next_attempt_at, created_at, updated_at
)
VALUES ($1, $2, $3, now(), now(), now())
ON CONFLICT (checkpoint_object_id) DO NOTHING
