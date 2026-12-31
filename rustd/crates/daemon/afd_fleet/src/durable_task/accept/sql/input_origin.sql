SELECT t.objective, t.generation, t.status AS state,
       EXISTS (
           SELECT 1 FROM loops.active_turns a
           WHERE a.durable_task_id = t.id AND a.durable_task_generation = t.generation
             AND a.producer IS DISTINCT FROM $4
       ) AS queued
FROM fleet.tasks t
WHERE t.id = $1 AND t.fleet_id = $2 AND t.workspace_id = $3
