SELECT t.objective, t.generation, t.status AS state,
       EXISTS (SELECT 1 FROM thread.turns a WHERE a.durable_task_id = t.id AND a.durable_task_generation = t.generation AND a.settled_at IS NULL) AS queued
FROM fleet.durable_tasks t
WHERE t.id = $1 AND t.fleet_id = $2 AND t.workspace_id = $3
