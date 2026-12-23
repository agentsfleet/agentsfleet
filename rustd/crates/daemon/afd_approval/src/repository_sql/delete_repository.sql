WITH owner AS (
    SELECT id FROM fleet.fleets WHERE id = $2 AND workspace_id = $3
), removed AS (
    DELETE FROM fleet.repositories r
    USING owner o
    WHERE r.id = $1 AND r.fleet_id = o.id
    RETURNING r.id
)
SELECT EXISTS (SELECT 1 FROM owner) AS fleet_exists,
       EXISTS (SELECT 1 FROM removed) AS removed
