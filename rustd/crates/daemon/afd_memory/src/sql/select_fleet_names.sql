SELECT id, name
  FROM fleet.fleets
 WHERE workspace_id = $1
   AND id = ANY($2::uuid[])
