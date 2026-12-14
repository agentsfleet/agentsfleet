-- Coarse check per pass and replica over `loops.threads` and `loops.active_turns`.
--
-- $1 probed runners · $2 whether a checkpointed turn may be reassigned ·
-- $3 durable task ready status · $4 durable task running status
WITH live AS MATERIALIZED (
    SELECT s.id
    FROM loops.threads s
    LEFT JOIN runner.connections c ON c.id = s.active_connection_id
    WHERE s.id IN (SELECT DISTINCT u.thread_id FROM loops.active_turns u)
      AND ((s.active_connection_id IS NOT NULL AND c.closed_at IS NULL AND c.heartbeat_expires_at > statement_timestamp())
           OR (s.active_connection_id IS NULL AND s.run_expires_at > statement_timestamp()))
), probe AS MATERIALIZED (
    SELECT EXISTS (
        SELECT 1 FROM loops.active_turns a
        WHERE a.producer IS NOT NULL
          AND ($2::boolean OR a.durable_task_id IS NOT NULL OR NOT EXISTS (
              SELECT 1 FROM loops.active_turns saved
              JOIN runner.checkpoint_heads ch ON ch.turn_id = saved.id
              WHERE saved.thread_id = a.thread_id AND saved.sequence <= a.sequence
                AND saved.durable_task_id IS NULL
                AND saved.durable_task_generation IS NULL
                AND ch.head_checkpoint_id IS NOT NULL
          ))
          AND (a.durable_task_id IS NULL OR EXISTS (
              SELECT 1 FROM fleet.tasks t
              WHERE t.id = a.durable_task_id
                AND t.generation = a.durable_task_generation
                AND t.fleet_id = a.fleet_id
                AND t.workspace_id = a.workspace_id
                AND t.status IN ($3, $4)
                AND t.terminal_at IS NULL
          ))
          AND a.thread_id NOT IN (SELECT id FROM live)
    ) AS pending
)
SELECT
    probe.pending,
    CASE WHEN probe.pending THEN ARRAY(
        SELECT r.id FROM runner.runners r
        WHERE r.id = ANY($1) AND r.tenant_id IS NOT NULL
          AND NOT EXISTS (
              SELECT 1 FROM fleet.fleets f
              JOIN loops.active_turns a ON a.fleet_id = f.id
              WHERE f.tenant_id = r.tenant_id
              AND ($2::boolean OR a.durable_task_id IS NOT NULL OR NOT EXISTS (
                  SELECT 1 FROM loops.active_turns saved
                  JOIN runner.checkpoint_heads ch ON ch.turn_id = saved.id
                  WHERE saved.thread_id = a.thread_id AND saved.sequence <= a.sequence
                    AND saved.durable_task_id IS NULL
                    AND saved.durable_task_generation IS NULL
                    AND ch.head_checkpoint_id IS NOT NULL
              ))
              AND (a.durable_task_id IS NULL OR EXISTS (
                  SELECT 1 FROM fleet.tasks t
                  WHERE t.id = a.durable_task_id
                    AND t.generation = a.durable_task_generation
                    AND t.fleet_id = a.fleet_id
                    AND t.workspace_id = a.workspace_id
                    AND t.status IN ($3, $4)
                    AND t.terminal_at IS NULL
              ))
              AND a.thread_id NOT IN (SELECT id FROM live)
          )
        ORDER BY r.id
    ) ELSE ARRAY[]::uuid[] END AS idle
FROM probe
