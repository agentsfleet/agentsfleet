SELECT s.id
FROM thread.threads s
JOIN thread.runs l ON s.id = COALESCE(l.durable_task_id, l.fleet_id)
WHERE l.id = $1 AND l.runner_id = $2
FOR NO KEY UPDATE OF s
