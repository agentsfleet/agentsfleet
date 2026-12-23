-- Whether a fleet has an active restriction on `(resource_namespace, resource_name)`.
-- $1 fleet_id, $2 resource_namespace, $3 resource_name.
SELECT EXISTS(
  SELECT 1
  FROM fleet.access_restrictions
  WHERE fleet_id = $1
    AND resource_namespace = $2
    AND resource_name = $3
)
