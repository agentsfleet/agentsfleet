-- Locks a waiting durable task row on its expected head before blocking or waking.
-- $1 durable_task_id · $2 fleet_id · $3 workspace_id · $4 expected wait_head
SELECT status, resource_version
FROM fleet.tasks
WHERE id = $1
  AND fleet_id = $2
  AND workspace_id = $3
  AND wait_head = $4
  AND wait_cancelled_at IS NULL
FOR UPDATE
