UPDATE connector.integration_grants g
   SET service = $3, updated_at = now()
  FROM fleet.fleets f
 WHERE g.fleet_id = f.id
   AND f.workspace_id = $1
   AND g.service = $2
   AND g.grant_type = $4
   AND g.status = $5
   AND NOT EXISTS (
       SELECT 1 FROM connector.integration_grants e
        WHERE e.fleet_id = g.fleet_id
          AND e.grant_type = $4
          AND e.service = $3
   )
