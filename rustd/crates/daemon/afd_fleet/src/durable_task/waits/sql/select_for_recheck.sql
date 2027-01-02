-- Reads the waiting task's bound PR target and live wait state for out-of-tx `wait_recheck` (`M266_001` §4).
-- $1 durable_task_id · $2 states hearing check results
SELECT workspace_id, fleet_id, generation, target, (wait_state->>'sequence')::bigint AS sequence,
       wait_state->'checks' AS observed_checks
FROM fleet.tasks
WHERE id = $1
  AND status = ANY($2)
  AND terminal_at IS NULL
  AND wait_cancelled_at IS NULL
  AND wait_head = target->>'head'
  AND (wait_state->>'sequence')::bigint > 0
