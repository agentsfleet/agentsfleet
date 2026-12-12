SELECT request_json::text
  FROM loops.messages
 WHERE id = $1
