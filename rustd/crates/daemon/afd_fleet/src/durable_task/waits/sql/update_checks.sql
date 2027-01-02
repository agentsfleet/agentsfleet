-- Persists aggregated pull-request check state on a live wait (`M266_001` §4).
-- Caller holds the task lock. Asynchronous reads first match lock_live_wait.sql.
-- $1 durable_task_id · $2 expected head · $3 updated wait_checks jsonb
UPDATE fleet.tasks
SET wait_state = wait_state || jsonb_build_object('checks', $3::jsonb, 'updated_at', now()::timestamptz(3)),
    updated_at = now()
WHERE id = $1
  AND wait_head = $2
  AND wait_head IS NOT NULL
  AND wait_cancelled_at IS NULL
