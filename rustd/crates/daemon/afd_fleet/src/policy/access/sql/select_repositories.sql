SELECT provider, repository, base_branch
  FROM fleet.repositories
 WHERE fleet_id = $1
 ORDER BY created_at, id
