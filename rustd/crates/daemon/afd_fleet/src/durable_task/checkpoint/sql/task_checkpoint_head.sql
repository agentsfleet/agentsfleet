SELECT CASE
           WHEN c.id IS NOT NULL
            AND c.ready_at IS NOT NULL
            AND c.abandoned_at IS NULL
           THEN c.id
           ELSE NULL
       END AS checkpoint_id
FROM fleet.tasks t
LEFT JOIN runner.checkpoints c
  ON c.id = t.checkpoint_id AND c.durable_task_id = t.id
WHERE t.id = $1 AND t.fleet_id = $2 AND t.workspace_id = $3
