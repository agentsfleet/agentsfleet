WITH changed AS (
    UPDATE fleet.artifacts f
    SET cancelled_at = CASE WHEN $5 THEN now() END, interrupted_at = NULL, updated_at = now(),
        bucket_reference = CASE WHEN NOT $5 THEN f.bucket_reference END,
        multipart_id = CASE WHEN NOT $5 THEN f.multipart_id END,
        part_etags = CASE WHEN $5 THEN '{}' ELSE f.part_etags END,
        part_sha256 = CASE WHEN $5 THEN '{}' ELSE f.part_sha256 END
    FROM loops.done_turns d
    WHERE f.workspace_id=$1 AND f.fleet_id=$2 AND f.turn_id=$3 AND f.id=$4
        AND d.id=f.turn_id AND d.run_fence=f.run_fence
        AND d.workspace_id=f.workspace_id AND d.fleet_id=f.fleet_id
        AND d.opened_at IS NOT NULL AND d.failure_reason IS NULL AND d.answer_text IS NOT NULL
        AND f.stored_at IS NULL AND f.cancelled_at IS NULL AND f.expires_at > now()
        AND ($5 OR f.interrupted_at IS NOT NULL)
    RETURNING f.id
)
SELECT EXISTS(SELECT 1 FROM changed)
