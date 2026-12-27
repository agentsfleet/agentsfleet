WITH ws AS MATERIALIZED (
    SELECT id FROM identity.lock_workspace($1)
)
SELECT s.id
FROM ws
CROSS JOIN LATERAL identity.lock_workspace_storage(ws.id) AS s
