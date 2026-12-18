INSERT INTO runner.checkpoint_purges (
    checkpoint_object_id, workspace_id, bucket_reference,
    next_attempt_at, created_at, updated_at
)
VALUES ($1, $2, $3, now(), now(), clock_timestamp())
ON CONFLICT (checkpoint_object_id) DO UPDATE
SET next_attempt_at = now(),
    updated_at = clock_timestamp()
