-- What one run authorises a mint to reach: scoped to `(run_id, runner_id)` so foreign or missing
-- runs answer no row (404), while a superseded or mismatched `fencing_token` is distinguished in
-- Rust and refused with HTTP 409 `RUN_STALE_FENCING_TOKEN` (`M266_001` §4).
--
-- $1 run · $2 runner · $3 the active run status
WITH instant AS MATERIALIZED (
  SELECT statement_timestamp() AS read_at
)
SELECT l.workspace_id, l.fleet_id, l.turn_id,
       l.durable_task_id IS NOT NULL AS tasked,
       l.fencing_token AS run_fence,
       COALESCE(a.fencing_token, l.fencing_token) AS live_fence,
       (l.status = $3 AND l.cancel_requested_at IS NULL AND l.run_expires_at > instant.read_at) AS live
FROM thread.runs l
CROSS JOIN instant
LEFT JOIN thread.threads a ON a.id = COALESCE(l.durable_task_id, l.fleet_id)
WHERE l.id = $1 AND l.runner_id = $2
