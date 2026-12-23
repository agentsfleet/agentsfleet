INSERT INTO fleet.access_restrictions
  (id, fleet_id, resource_namespace, resource_name, created_at)
VALUES ($1, $2, $3, $4, coalesce($5::timestamptz, now()))
