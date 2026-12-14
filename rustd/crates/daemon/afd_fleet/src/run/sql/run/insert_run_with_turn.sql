-- Opens an `loops.runs` row under the caller's host lock and lane fence, binding
-- `loops.threads.active_run_id` in the same statement.
WITH instant AS MATERIALIZED (
  SELECT clock_timestamp() AS checked_at
), host AS MATERIALIZED (
  SELECT r.id
  FROM runner.runners r CROSS JOIN instant i
  WHERE r.id = $2
    AND (SELECT count(*) FROM loops.runs l
          LEFT JOIN runner.connections c ON c.id = l.active_connection_id
          WHERE l.runner_id = $2 AND l.status = $11
            AND ((l.active_connection_id IS NOT NULL AND c.closed_at IS NULL
                  AND c.heartbeat_expires_at > i.checked_at
                  AND (l.durable_task_execution_deadline_at IS NULL
                       OR l.durable_task_execution_deadline_at > i.checked_at))
                 OR (l.active_connection_id IS NULL AND l.run_expires_at > i.checked_at)))
      < r.worker_count
), held AS (
  UPDATE loops.threads s
  SET active_run_id = $1,
      updated_at = now()
  WHERE s.id = $18::uuid AND s.fleet_id = $3 AND s.fencing_token = $10
    AND (CASE
           WHEN s.active_connection_id IS NULL THEN s.run_expires_at
           ELSE COALESCE(
             (SELECT CASE WHEN c.closed_at IS NULL THEN c.heartbeat_expires_at
                          ELSE LEAST(c.closed_at, c.heartbeat_expires_at) END
                FROM runner.connections c WHERE c.id = s.active_connection_id),
             s.run_expires_at
           )
         END) > (SELECT checked_at FROM instant)
    AND $15 > (SELECT checked_at FROM instant)
    AND EXISTS (SELECT 1 FROM host)
  RETURNING s.id, s.fleet_id, s.run_expires_at, s.active_connection_id
), cleared_park AS (
  DELETE FROM runner.parks pk
  WHERE pk.thread_id = $18::uuid AND $16::uuid IS NULL AND EXISTS (SELECT 1 FROM held)
), after_lock AS MATERIALIZED (
  SELECT clock_timestamp() AS checked_at FROM (SELECT count(*) FROM held) locked
), head AS MATERIALIZED (
  SELECT e.id
  FROM loops.active_turns e
  WHERE e.fleet_id = $3 AND e.id = $6 AND e.run_fence = $10
    AND EXISTS (SELECT 1 FROM held)
  FOR SHARE OF e
), inserted AS (
  INSERT INTO loops.runs
  (id, thread_id, runner_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at,
   durable_task_id, posture, provider, model, last_metered_at,
   fencing_token, run_expires_at, active_connection_id, status, decision_snapshot, created_at, updated_at)
  SELECT $1, h.id, $2, $3, $4, $5, e.id, $12,
         $16, $7, $8, $9, a.checked_at,
         $10, h.run_expires_at, COALESCE($17::uuid, h.active_connection_id), $11, $13, a.checked_at, a.checked_at
  FROM held h
  CROSS JOIN after_lock a
  CROSS JOIN head e
  JOIN fleet.fleets f ON f.id = $3 AND f.workspace_id = $4 AND f.tenant_id = $5
  WHERE h.run_expires_at > a.checked_at
    AND $15 > a.checked_at
  RETURNING id, runner_id, fleet_id, turn_id, created_at
), chosen AS (
  UPDATE runner.runners
  SET run_version = run_version + 1, updated_at = now()
  WHERE id = $2 AND run_version = $14::bigint AND EXISTS (SELECT 1 FROM inserted)
  RETURNING id
)
SELECT created_at FROM inserted
WHERE EXISTS (SELECT 1 FROM chosen)
