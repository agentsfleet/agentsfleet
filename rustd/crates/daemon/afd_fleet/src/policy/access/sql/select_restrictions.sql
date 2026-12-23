SELECT resource_namespace, resource_name
  FROM fleet.access_restrictions
 WHERE fleet_id = $1
 ORDER BY resource_namespace, resource_name
