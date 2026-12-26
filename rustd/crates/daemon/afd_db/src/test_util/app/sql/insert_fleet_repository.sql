INSERT INTO fleet.repositories
  (id, fleet_id, provider, repository, base_branch, created_at, updated_at)
VALUES ($1, $2, $3, $4, $5, coalesce($6::timestamptz, now()), coalesce($6::timestamptz, now()))
