DELETE FROM connector.integration_grants e
 USING connector.integration_grants old, fleet.fleets f
 WHERE old.fleet_id = f.id
   AND f.workspace_id = $1
   AND old.service = $2
   AND old.grant_type = $4
   AND old.status = $5
   AND e.fleet_id = old.fleet_id
   AND e.grant_type = $4
   AND e.service = $3
