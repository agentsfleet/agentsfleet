-- Release expired transfers in bounded batches. The trigger records the abort.
WITH expired AS (
    SELECT id FROM fleet.artifacts WHERE stored_at IS NULL AND bucket_reference IS NOT NULL
        AND expires_at <= statement_timestamp()
    ORDER BY expires_at LIMIT $1 FOR UPDATE SKIP LOCKED
), discarded AS (
    UPDATE fleet.artifacts AS a SET bucket_reference = NULL, multipart_id = NULL,
        part_etags = DEFAULT, part_sha256 = DEFAULT, updated_at = now()
    FROM expired WHERE a.id = expired.id
), due AS MATERIALIZED (
    SELECT checkpoint_object_id FROM runner.checkpoint_purges
    WHERE next_attempt_at <= statement_timestamp()
    ORDER BY next_attempt_at, checkpoint_object_id LIMIT $1 FOR UPDATE SKIP LOCKED
)
UPDATE runner.checkpoint_purges p SET next_attempt_at = clock_timestamp() + make_interval(secs => $2), updated_at = GREATEST(clock_timestamp(), p.updated_at + interval '1 millisecond')
FROM due WHERE p.checkpoint_object_id = due.checkpoint_object_id
RETURNING p.checkpoint_object_id, p.workspace_id, p.bucket_reference, p.multipart_id, p.updated_at
