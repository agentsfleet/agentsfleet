UPDATE loops.done_connector_turns
   SET delivered_at = now(),
       updated_at   = now()
 WHERE id = $1 AND receipt = $2 AND delivered_at IS NULL AND abandoned_at IS NULL
