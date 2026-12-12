SELECT id FROM loops.threads
WHERE fleet_id = $1
ORDER BY id
FOR NO KEY UPDATE
