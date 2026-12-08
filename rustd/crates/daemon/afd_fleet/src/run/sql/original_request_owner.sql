-- The run is taken first, in the order every metering pass takes: run, then the wallet these
-- lines debit, then the durable task, whose runtime cursor on this run is advanced last. The
-- usage key, not this lock, refuses a line billed twice. NO KEY UPDATE, the mode that cursor
-- update takes, lets an item insert's foreign-key check on the run through.
WITH owned AS MATERIALIZED (
  SELECT l.created_at,
         CASE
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
         END AS effective_expires_at,
         l.tenant_id, l.workspace_id, l.fleet_id, l.turn_id
  FROM thread.runs l
  JOIN thread.turns e ON e.id = l.turn_id AND e.thread_id = l.fleet_id
  LEFT JOIN runner.connections c ON c.id = l.active_conn_id
  WHERE l.id = $1 AND l.runner_id = $2
  FOR NO KEY UPDATE OF l
), instant AS MATERIALIZED (
  -- Read once the run lock is held, so a lock wait cannot make the slice end
  -- before the moment this statement owns the run.
  SELECT clock_timestamp() AS checked_at FROM (SELECT count(*) FROM owned) locked
)
SELECT 0::bigint AS runtime_seq, LEAST(i.checked_at, o.effective_expires_at) AS checked_at,
       o.created_at AS started_at, 0::bigint AS d_ms, o.tenant_id,
       o.workspace_id, o.fleet_id, f.name AS fleet_name, o.turn_id
FROM owned o
CROSS JOIN instant i
LEFT JOIN fleet.fleets f ON f.id = o.fleet_id AND f.workspace_id = o.workspace_id
