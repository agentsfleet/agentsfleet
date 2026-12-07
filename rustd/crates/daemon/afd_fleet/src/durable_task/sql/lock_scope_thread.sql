SELECT id FROM thread.threads
WHERE fleet_id = $1
ORDER BY id
FOR NO KEY UPDATE
