-- What one run authorises a mint to reach: scoped to `(run_id, runner_id)` so foreign or missing
-- runs answer no row (404), while a superseded or mismatched `fencing_token` is distinguished in
-- Rust and refused with HTTP 409 `RUN_STALE_FENCING_TOKEN`.
--
-- $1 run · $2 runner · $3 the active run status
WITH instant AS MATERIALIZED (
  SELECT statement_timestamp() AS read_at
)
SELECT l.workspace_id, l.fleet_id, l.turn_id,
       l.durable_task_id IS NOT NULL AS tasked,
       l.fencing_token AS run_fence,
       COALESCE(a.fencing_token, l.fencing_token) AS live_fence,
       (l.status = $3 AND l.cancel_requested_at IS NULL
        AND (CASE
               WHEN l.active_conn_id IS NULL THEN l.run_expires_at
               WHEN c.closed_at IS NULL THEN LEAST(
                   c.lease_expires_at,
                   COALESCE(l.durable_task_execution_deadline_at, c.lease_expires_at)
               )
               ELSE LEAST(
                   c.closed_at,
                   c.lease_expires_at,
                   COALESCE(l.durable_task_execution_deadline_at, c.lease_expires_at)
               )
             END) > instant.read_at) AS live
FROM thread.runs l
CROSS JOIN instant
LEFT JOIN thread.threads a ON a.id = COALESCE(l.durable_task_id, l.fleet_id)
LEFT JOIN runner.connections c ON c.id = l.active_conn_id
WHERE l.id = $1 AND l.runner_id = $2
