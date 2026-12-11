SELECT request_json::text
  FROM exec.messages
 WHERE id = $1
