UPDATE fleet.schedules
   SET cron_expression  = $2,
       timezone         = $3,
       message          = $4,
       desired_status   = $5,
       exact_timing     = $6,
       max_iterations   = $7,
       daemon           = $8,
       resource_version = resource_version + 1,
       updated_at       = now()
 WHERE id = $1
   AND fleet_id = $9
