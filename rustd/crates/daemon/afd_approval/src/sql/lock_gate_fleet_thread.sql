-- Locks the fleet (`FOR KEY SHARE`) and chat thread (`FOR NO KEY UPDATE`) of an
-- open approval gate in canonical `fleet -> threads` order so `resolve_gate.sql`
-- runs under a fresh READ COMMITTED snapshot after any concurrent fleet archive
-- or restore request commits.
-- $1 action_id · $2 fleet_id (optional)
WITH fleet AS MATERIALIZED (
    SELECT f.id
    FROM fleet.fleets f
    WHERE f.id IN (
        SELECT g.fleet_id FROM fleet.approvals g
         WHERE g.action_id = $1 AND g.resolved_at IS NULL
           AND (g.fleet_id = $2 OR $2 IS NULL)
    )
    ORDER BY f.id
    FOR KEY SHARE OF f
), thread AS MATERIALIZED (
    SELECT s.id
    FROM loops.threads s
    WHERE s.id IN (SELECT id FROM fleet) AND s.fleet_id IN (SELECT id FROM fleet)
    ORDER BY s.id
    FOR NO KEY UPDATE OF s
)
SELECT EXISTS (SELECT 1 FROM fleet) AND (SELECT COUNT(*) FROM thread) >= 0 AS locked
