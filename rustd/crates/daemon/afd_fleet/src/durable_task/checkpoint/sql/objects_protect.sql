WITH updated AS (
    UPDATE runner.checkpoint_objects
    SET reclaim_after_at = COALESCE($3::timestamptz, clock_timestamp()) + make_interval(secs => $2),
        updated_at = now()
    -- Only a deadline that moves is written: a transfer repeated under one pin rewrites nothing.
    WHERE id = ANY($1)
      AND reclaim_after_at < COALESCE($3::timestamptz, clock_timestamp()) + make_interval(secs => $2)
    RETURNING id
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM updated) _updated
)
SELECT checked_at FROM clock
