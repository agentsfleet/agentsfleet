SELECT id, title, status AS state, resource_version, generation, created_at, expires_at
FROM fleet.durable_tasks
WHERE fleet_id = $1 AND workspace_id = $2
  AND terminal_at IS NULL
  AND (created_at, id) < (COALESCE($3::timestamptz, 'infinity'::timestamptz), $4)
ORDER BY created_at DESC, id DESC
LIMIT $5
