SELECT t.id
  FROM exec.attempts l
  JOIN fleet.durable_tasks t
    ON t.id = l.durable_task_id
   AND t.fleet_id = l.fleet_id
   AND t.workspace_id = l.workspace_id
 WHERE l.id = $1 AND l.durable_task_id IS NOT NULL
 FOR UPDATE OF t
