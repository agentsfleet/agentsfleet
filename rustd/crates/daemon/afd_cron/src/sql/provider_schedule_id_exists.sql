SELECT EXISTS (
         SELECT 1 FROM fleet.fleets WHERE id = $1 AND workspace_id = $2
       ) AS owned,
       ($3::text IS NOT NULL AND EXISTS (
         SELECT 1 FROM fleet.schedules
          WHERE fleet_id = $1 AND provider_schedule_id = $3
       )) AS duplicate
