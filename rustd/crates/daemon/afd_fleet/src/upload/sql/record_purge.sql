INSERT INTO runner.checkpoint_purges AS p (
    checkpoint_object_id, workspace_id, bucket_reference,
    next_attempt_at, created_at, updated_at
)
VALUES ($1, $2, $3, now(), now(), clock_timestamp())
ON CONFLICT (checkpoint_object_id) DO UPDATE
SET next_attempt_at = now(),
    updated_at = GREATEST(clock_timestamp(), p.updated_at + interval '1 millisecond')
