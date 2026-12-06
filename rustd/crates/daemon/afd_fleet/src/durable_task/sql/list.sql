WITH owner AS (
    SELECT id FROM fleet.fleets WHERE id = $1 AND workspace_id = $2
), page AS (
    SELECT id, title, status AS state, resource_version, generation, created_at, expires_at
    FROM fleet.durable_tasks
    WHERE fleet_id = $1 AND workspace_id = $2
      AND terminal_at IS NULL
      AND (created_at, id) < (COALESCE($3::timestamptz, 'infinity'::timestamptz), $4)
    ORDER BY created_at DESC, id DESC
    LIMIT $5
)
SELECT p.id, p.title, p.state, p.resource_version, p.generation, p.created_at, p.expires_at
FROM owner o
LEFT JOIN page p ON true
ORDER BY p.created_at DESC NULLS LAST, p.id DESC NULLS LAST
