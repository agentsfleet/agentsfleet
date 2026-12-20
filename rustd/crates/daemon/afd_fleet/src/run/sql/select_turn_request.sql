SELECT request_json::text
  FROM loops.done_turns
 WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
