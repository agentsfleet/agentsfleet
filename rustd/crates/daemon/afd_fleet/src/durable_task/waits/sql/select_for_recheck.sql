-- Reads the waiting task's bound PR target and live wait state for out-of-tx `wait_recheck` (`M266_001` §4).
-- $1 durable_task_id
SELECT workspace_id, fleet_id, status, generation, target, wait_expected_head, wait_cancelled_at,
       (terminal_at IS NULL
        AND expires_at > clock_timestamp()
        AND used_runs < max_runs
        AND used_running_nanos < max_running_nanos) AS can_resume
FROM fleet.durable_tasks
WHERE id = $1
