WITH refs AS (
    INSERT INTO runner.checkpoint_object_refs (checkpoint_id, workspace_id, checkpoint_object_id, created_at)
    SELECT $1, $2, unnest($3::uuid[]), now()
    ON CONFLICT DO NOTHING
    RETURNING checkpoint_object_id
), protected AS (
    UPDATE runner.checkpoint_objects
    SET reclaim_after_at = $5::timestamptz + make_interval(secs => $4), updated_at = now()
    WHERE id = ANY($3) AND reclaim_after_at < $5::timestamptz + make_interval(secs => $4)
    RETURNING id
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (
        SELECT count(*) FROM (
            SELECT 1 FROM refs
            UNION ALL
            SELECT 1 FROM protected
        ) _w
    ) _done
)
SELECT checked_at FROM clock
