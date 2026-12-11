DELETE FROM memory.entries
 WHERE id = $1
   AND fleet_id = $2
   AND workspace_id = $3
