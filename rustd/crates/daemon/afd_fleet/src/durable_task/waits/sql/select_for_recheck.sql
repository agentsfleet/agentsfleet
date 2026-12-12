-- Reads the waiting task's bound PR target and live wait state for out-of-tx `wait_recheck` (`M266_001` §4).
-- $1 durable_task_id
SELECT workspace_id, fleet_id, status, generation, target, wait_head AS wait_expected_head, wait_cancelled_at
FROM fleet.tasks
WHERE id = $1
