-- Coarse check per pass and replica over `exec.lanes` and `exec.inbox`.
--
-- $1 probed runners · $2 whether a checkpointed turn may be reassigned ·
-- $3 durable task ready status · $4 durable task running status
WITH live AS MATERIALIZED (
    SELECT s.id
    FROM exec.lanes s
    LEFT JOIN runner.connections c ON c.id = s.active_conn_id
    WHERE s.id IN (SELECT DISTINCT u.lane_id FROM exec.inbox u)
      AND ((s.active_conn_id IS NOT NULL AND c.closed_at IS NULL AND c.lease_expires_at > statement_timestamp())
           OR (s.active_conn_id IS NULL AND s.run_expires_at > statement_timestamp()))
), probe AS MATERIALIZED (
    SELECT EXISTS (
        SELECT 1 FROM exec.inbox a
        WHERE a.producer IS NOT NULL
          AND ($2::boolean OR a.durable_task_id IS NOT NULL OR NOT EXISTS (
              SELECT 1 FROM exec.inbox saved
              JOIN runner.checkpoint_heads ch ON ch.turn_id = saved.id
              WHERE saved.lane_id = a.lane_id AND saved.sequence <= a.sequence
                AND saved.durable_task_id IS NULL
                AND saved.durable_task_generation IS NULL
                AND ch.head_checkpoint_id IS NOT NULL
          ))
          AND (a.durable_task_id IS NULL OR EXISTS (
              SELECT 1 FROM fleet.durable_tasks t
              WHERE t.id = a.durable_task_id
                AND t.generation = a.durable_task_generation
                AND t.fleet_id = a.fleet_id
                AND t.workspace_id = a.workspace_id
                AND t.status IN ($3, $4)
                AND t.terminal_at IS NULL
                AND t.expires_at > statement_timestamp()
                AND t.used_runs < t.max_runs
                AND t.used_model_nanos < t.max_model_nanos
                AND t.used_running_nanos < t.max_running_nanos
          ))
          AND a.lane_id NOT IN (SELECT id FROM live)
    ) AS pending
)
SELECT
    probe.pending,
    CASE WHEN probe.pending THEN ARRAY(
        SELECT r.id FROM runner.runners r
        WHERE r.id = ANY($1) AND r.tenant_id IS NOT NULL
          AND NOT EXISTS (
              SELECT 1 FROM fleet.fleets f
              JOIN exec.inbox a ON a.fleet_id = f.id
              WHERE f.tenant_id = r.tenant_id
              AND ($2::boolean OR a.durable_task_id IS NOT NULL OR NOT EXISTS (
                  SELECT 1 FROM exec.inbox saved
                  JOIN runner.checkpoint_heads ch ON ch.turn_id = saved.id
                  WHERE saved.lane_id = a.lane_id AND saved.sequence <= a.sequence
                    AND saved.durable_task_id IS NULL
                    AND saved.durable_task_generation IS NULL
                    AND ch.head_checkpoint_id IS NOT NULL
              ))
              AND (a.durable_task_id IS NULL OR EXISTS (
                  SELECT 1 FROM fleet.durable_tasks t
                  WHERE t.id = a.durable_task_id
                    AND t.generation = a.durable_task_generation
                    AND t.fleet_id = a.fleet_id
                    AND t.workspace_id = a.workspace_id
                    AND t.status IN ($3, $4)
                    AND t.terminal_at IS NULL
                    AND t.expires_at > statement_timestamp()
                    AND t.used_runs < t.max_runs
                    AND t.used_model_nanos < t.max_model_nanos
                    AND t.used_running_nanos < t.max_running_nanos
              ))
              AND a.lane_id NOT IN (SELECT id FROM live)
          )
        ORDER BY r.id
    ) ELSE ARRAY[]::uuid[] END AS idle
FROM probe
