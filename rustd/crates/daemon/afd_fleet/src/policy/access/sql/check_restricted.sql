SELECT EXISTS (
    SELECT 1
      FROM fleet.access_restrictions
     WHERE fleet_id = $1
       AND resource_namespace = $2
       AND resource_name = $3
)
