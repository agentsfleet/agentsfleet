WITH owner AS (
    SELECT id FROM fleet.fleets WHERE id = $2 AND workspace_id = $3
), inserted AS (
    INSERT INTO fleet.repositories
        (id, fleet_id, provider, repository, base_branch, created_at)
    SELECT $1, o.id, $4, $5, $6, now()
    FROM owner o
    RETURNING id, provider, repository, base_branch, created_at
)
SELECT EXISTS (SELECT 1 FROM owner) AS fleet_exists,
       i.id, i.provider, i.repository, i.base_branch, i.created_at
FROM (SELECT 1) one
LEFT JOIN inserted i ON true
