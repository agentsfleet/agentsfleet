-- The delete trigger queues expired blocks for the next purge batch.
WITH expired AS (
    SELECT b.id FROM fleet.artifacts a JOIN fleet.artifact_blocks b ON b.artifact_id = a.id
    WHERE a.stored_at IS NULL AND LEAST(a.cancelled_at, a.expires_at) <= statement_timestamp()
    ORDER BY LEAST(a.cancelled_at, a.expires_at) LIMIT $1 FOR UPDATE OF a SKIP LOCKED
), discarded AS (
    DELETE FROM fleet.artifact_blocks b USING expired WHERE b.id = expired.id
), due AS MATERIALIZED (
    SELECT checkpoint_object_id FROM runner.checkpoint_purges
    WHERE next_attempt_at <= statement_timestamp()
    ORDER BY next_attempt_at, checkpoint_object_id LIMIT $1 FOR UPDATE SKIP LOCKED
)
UPDATE runner.checkpoint_purges p SET next_attempt_at = clock_timestamp() + make_interval(secs => $2), updated_at = GREATEST(clock_timestamp(), p.updated_at + interval '1 millisecond')
FROM due WHERE p.checkpoint_object_id = due.checkpoint_object_id
RETURNING p.checkpoint_object_id, p.workspace_id, p.bucket_reference, p.updated_at
