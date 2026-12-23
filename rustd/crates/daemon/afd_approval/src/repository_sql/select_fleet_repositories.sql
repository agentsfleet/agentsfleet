SELECT r.id, r.provider, r.repository, r.base_branch, r.created_at
FROM fleet.fleets f
LEFT JOIN fleet.repositories r ON r.fleet_id = f.id
WHERE f.id = $1 AND f.workspace_id = $2
ORDER BY r.created_at ASC NULLS LAST, r.id ASC NULLS LAST
