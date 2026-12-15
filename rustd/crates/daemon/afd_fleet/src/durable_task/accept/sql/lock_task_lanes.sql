-- Locks steered durable-task lanes in canonical id order (`loops.threads -> fleet.tasks`)
-- before `input::accept` locks `fleet.tasks`, preventing AB-BA deadlocks with `admit_one.sql`.
SELECT l.id
FROM loops.threads l
WHERE l.id = ANY($1::uuid[])
  AND l.fleet_id = $2
  AND l.workspace_id = $3
ORDER BY l.id
FOR NO KEY UPDATE OF l
