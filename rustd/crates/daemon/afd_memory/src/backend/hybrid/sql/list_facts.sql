SELECT id, content, updated_at
  FROM memory.entries
 WHERE fleet_id = $1
   AND workspace_id = $2
   AND category = $3
 ORDER BY updated_at DESC, id DESC
 LIMIT $4
