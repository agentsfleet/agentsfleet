-- Idempotently inserts an access restriction without UPDATE (table is append-only),
-- serializing on canonical `fleet -> threads` order so concurrent restrict/restore
-- calls never observe an inconsistent CTE snapshot.
-- $1 id · $2 fleet_id · $3 workspace_id · $4 resource_namespace · $5 resource_name · $6 actor
WITH owner AS MATERIALIZED (
    SELECT id FROM fleet.fleets
    WHERE id = $2 AND workspace_id = $3
    ORDER BY id
    FOR KEY SHARE
), thread AS MATERIALIZED (
    SELECT id FROM loops.threads
    WHERE id IN (SELECT id FROM owner) AND fleet_id IN (SELECT id FROM owner)
    ORDER BY id
    FOR NO KEY UPDATE
), inserted AS (
    INSERT INTO fleet.access_restrictions
        (id, fleet_id, resource_namespace, resource_name, actor, created_at)
    SELECT $1, o.id, $4, $5, $6, now()
    FROM owner o
    WHERE EXISTS (SELECT 1 FROM thread)
    ON CONFLICT (fleet_id, resource_namespace, resource_name) DO NOTHING
    RETURNING id, resource_namespace, resource_name, actor, created_at, true AS created
), existing AS (
    SELECT r.id, r.resource_namespace, r.resource_name, r.actor, r.created_at, false AS created
    FROM fleet.access_restrictions r
    JOIN owner o ON o.id = r.fleet_id
    WHERE r.resource_namespace = $4 AND r.resource_name = $5
), chosen AS (
    SELECT * FROM inserted
    UNION ALL
    SELECT * FROM existing WHERE NOT EXISTS (SELECT 1 FROM inserted)
)
SELECT EXISTS (SELECT 1 FROM owner) AS fleet_exists,
       c.id, c.resource_namespace, c.resource_name, c.actor, c.created_at, c.created
FROM (SELECT 1) one
LEFT JOIN chosen c ON true
