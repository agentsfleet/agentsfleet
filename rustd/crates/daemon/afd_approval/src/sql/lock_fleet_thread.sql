-- Locks a fleet (`FOR KEY SHARE`) and its chat thread (`FOR NO KEY UPDATE`) in
-- canonical `fleet -> threads` order so subsequent statements in the same
-- transaction take a fresh READ COMMITTED snapshot after any concurrent writer commits.
-- $1 fleet_id · $2 workspace_id
WITH owner AS MATERIALIZED (
    SELECT f.id
    FROM fleet.fleets f
    WHERE f.id = $1 AND f.workspace_id = $2
    ORDER BY f.id
    FOR KEY SHARE OF f
), thread AS MATERIALIZED (
    SELECT s.id
    FROM loops.threads s
    WHERE s.id IN (SELECT id FROM owner) AND s.fleet_id IN (SELECT id FROM owner)
    ORDER BY s.id
    FOR NO KEY UPDATE OF s
)
SELECT EXISTS (SELECT 1 FROM owner) AND (SELECT COUNT(*) FROM thread) >= 0 AS fleet_exists
