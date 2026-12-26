DELETE FROM memory.entries
 WHERE id = ANY($1::uuid[])
   AND fleet_id = $2
   AND workspace_id = $3
   AND updated_at <= $4
RETURNING content
