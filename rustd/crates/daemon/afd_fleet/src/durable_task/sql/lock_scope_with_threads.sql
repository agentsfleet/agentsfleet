WITH workspace AS MATERIALIZED (
    SELECT id FROM identity.lock_workspace($2)
), fleet AS MATERIALIZED (
    SELECT f.id
    FROM fleet.fleets f
    JOIN workspace w ON w.id = f.workspace_id
    WHERE f.id = $1
    FOR KEY SHARE OF f
), threads AS MATERIALIZED (
    SELECT s.id
    FROM thread.threads s
    JOIN fleet f ON f.id = s.fleet_id
    ORDER BY s.id
    FOR NO KEY UPDATE OF s
)
SELECT f.id
FROM fleet f
LEFT JOIN LATERAL (SELECT count(*) FROM threads) locked ON true
