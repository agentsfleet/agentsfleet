SELECT request_json::text
  FROM loops.done_turns
 WHERE id = $1
