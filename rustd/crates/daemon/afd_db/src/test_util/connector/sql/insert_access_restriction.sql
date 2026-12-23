INSERT INTO fleet.access_restrictions
  (id, fleet_id, resource_namespace, resource_name, actor, created_at)
VALUES ($1, $2, $3, $4, $5, coalesce($6::timestamptz, now()))
