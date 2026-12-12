-- Pre-locks active runs of a durable task in canonical `id` order before
-- locking `fleet.durable_tasks`, enforcing the global DAG:
-- `loops.threads -> loops.runs -> fleet.durable_tasks -> billing`.
-- $1 durable_task_id · $2 fleet_id · $3 active run status
SELECT id
FROM loops.runs
WHERE durable_task_id = $1
  AND fleet_id = $2
  AND status = $3
ORDER BY id
FOR NO KEY UPDATE
