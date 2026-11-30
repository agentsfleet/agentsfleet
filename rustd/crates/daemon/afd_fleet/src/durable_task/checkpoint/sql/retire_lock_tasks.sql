-- The tasks that own a workspace's generations, held before any generation is deleted: a
-- capture holds its task, then its plan, and the delete clears a task's checkpoint.
SELECT d.id FROM fleet.durable_tasks d
WHERE d.workspace_id = $1
  AND d.id IN (SELECT c.durable_task_id FROM runner.checkpoints c WHERE c.workspace_id = $1)
ORDER BY d.id FOR UPDATE OF d
