-- The runners holding a live durable-task run in the base's workspace: any of
-- them may have a capture waiting for this base to be saved.
-- $1 base id · $2 active run status
SELECT DISTINCT a.runner_id
FROM runner.checkpoint_bases b
JOIN fleet.fleets f ON f.workspace_id = b.workspace_id
JOIN exec.attempts a ON a.fleet_id = f.id AND a.status = $2
WHERE b.id = $1
  AND a.durable_task_id IS NOT NULL
  AND a.runner_id IS NOT NULL
