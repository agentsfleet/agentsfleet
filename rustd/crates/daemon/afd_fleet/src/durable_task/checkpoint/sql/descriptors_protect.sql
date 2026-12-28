WITH updated AS (
    UPDATE runner.checkpoint_objects o
    SET ciphertext_digest = COALESCE(o.ciphertext_digest, n.digest),
        ciphertext_length = COALESCE(o.ciphertext_length, n.length),
        reclaim_after_at = GREATEST(o.reclaim_after_at, $4::timestamptz + make_interval(secs => $3)),
        updated_at = now()
    FROM jsonb_to_recordset($1::jsonb) AS n(id uuid, digest text, length bigint)
    WHERE o.id = n.id
      AND o.workspace_id = $2
      AND (o.ciphertext_digest IS NULL OR o.reclaim_after_at < $4::timestamptz + make_interval(secs => $3))
    RETURNING o.id
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM updated) _updated
)
SELECT checked_at FROM clock
