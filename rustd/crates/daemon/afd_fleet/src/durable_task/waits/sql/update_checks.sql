-- Persists aggregated pull-request check state on a live wait (`M266_001` §4).
-- $1 durable_task_id · $2 expected head · $3 updated wait_checks jsonb
UPDATE fleet.durable_tasks
SET wait_checks = $3,
    wait_updated_at = now(),
    updated_at = now()
WHERE id = $1
  AND wait_expected_head = $2
  AND wait_sequence IS NOT NULL
  AND wait_cancelled_at IS NULL
