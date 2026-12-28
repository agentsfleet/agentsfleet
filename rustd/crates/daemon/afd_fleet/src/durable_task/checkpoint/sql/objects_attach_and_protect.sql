WITH attached AS (
    INSERT INTO runner.checkpoint_object_refs
        (checkpoint_object_id, workspace_id, checkpoint_id, checkpoint_base_id, created_at)
    SELECT o.id, o.workspace_id, $3, $4, now()
    FROM runner.checkpoint_objects o
    WHERE o.id = ANY($1) AND o.workspace_id = $2 AND o.tombstoned_at IS NULL
    ON CONFLICT DO NOTHING
    RETURNING checkpoint_object_id
), protected AS (
    UPDATE runner.checkpoint_objects
    SET reclaim_after_at = $6::timestamptz + make_interval(secs => $5), updated_at = now()
    WHERE id = ANY($1) AND reclaim_after_at < $6::timestamptz + make_interval(secs => $5)
    RETURNING id
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (
        SELECT count(*) FROM (
            SELECT 1 FROM attached
            UNION ALL
            SELECT 1 FROM protected
        ) _w
    ) _done
)
SELECT checked_at FROM clock
