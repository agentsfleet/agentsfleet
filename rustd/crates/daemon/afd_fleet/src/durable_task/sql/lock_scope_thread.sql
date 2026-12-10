SELECT id FROM exec.lanes
WHERE fleet_id = $1
ORDER BY id
FOR NO KEY UPDATE
