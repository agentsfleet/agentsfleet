WITH locked AS MATERIALIZED (
    SELECT id, owner_run_id, owner_fence, kind, operation_id, resource_version, expires_at,
           operation_expires_at, released_at IS NOT NULL AS released
    FROM runner.checkpoint_pins
    WHERE checkpoint_id = $1 AND kind = $2 AND operation_id IS NOT NULL
    ORDER BY created_at, id
    LIMIT 1
    FOR UPDATE
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM locked) _locked
)
SELECT l.id, l.owner_run_id, l.owner_fence, l.kind, l.operation_id, l.resource_version,
       l.expires_at, l.operation_expires_at, l.released, c.checked_at
FROM locked l
CROSS JOIN clock c
