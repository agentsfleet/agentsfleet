UPDATE fleet.repositories
SET base_branch = $3, updated_at = now()
WHERE id = $1 AND fleet_id = $2
RETURNING id, provider, repository, base_branch, created_at
