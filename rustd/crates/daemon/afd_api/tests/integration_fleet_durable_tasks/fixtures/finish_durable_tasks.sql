UPDATE fleet.tasks
   SET status = $2, terminal_at = now(), updated_at = now(),
       version = version + 1
 WHERE fleet_id = $1 AND terminal_at IS NULL
