SELECT t.id
FROM thread.threads t JOIN thread.runs r ON t.id = COALESCE(r.durable_task_id, r.fleet_id)
WHERE r.id = $1 AND r.runner_id = $2
FOR SHARE OF t
