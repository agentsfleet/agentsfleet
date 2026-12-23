INSERT INTO fleet.repositories
  (id, fleet_id, provider, repository, base_branch, created_at)
VALUES ($1, $2, $3, $4, $5, coalesce($6::timestamptz, now()))
