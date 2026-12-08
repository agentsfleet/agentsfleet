-- One coarse check per pass and replica, never one query per idle worker.
-- `pending` answers whether an assignment pass may help: a false positive costs a
-- bounded pass, and a negative must not hide work. Assignments still decide tags,
-- policy, gates and capacity. EXISTS stops at the first match.
-- `idle` names the tenant runners among $1 whose tenant has nothing waiting,
-- read only when something waits. A tenant runner takes only its tenant's
-- work (`select_ledger_candidates.sql`), so an assignment on one of these cannot
-- run. A platform runner is never idle. Each tenant's check is the
-- `pending` check narrowed to that tenant, and stops at its first match.
--
-- $1 the probed runners · $2 whether a checkpointed turn may be reassigned
-- $3 durable task ready status · $4 durable task running status
-- Live rows are read once. An anti-join per waiting turn rescans them, which is
-- quadratic in concurrent runs; each queue maps to `COALESCE(durable_task_id, thread_id)`.
-- Only rows with an unsettled turn are read: a row outlives its work, so
-- reading every one would cost a pass more with each fleet or task ever made.
-- Expired, exhausted, or non-runnable durable tasks are filtered out (`M266_001` §4).
WITH live AS MATERIALIZED (
    SELECT s.id
    FROM thread.threads s
    LEFT JOIN runner.connections c ON c.id = s.active_conn_id
    WHERE s.id IN (SELECT COALESCE(u.durable_task_id, u.thread_id) FROM thread.turns u WHERE u.settled_at IS NULL)
      AND ((s.active_conn_id IS NOT NULL AND c.closed_at IS NULL AND c.lease_expires_at > statement_timestamp())
           OR (s.active_conn_id IS NULL AND s.run_expires_at > statement_timestamp()))
), probe AS MATERIALIZED (
    SELECT EXISTS (
        -- An admitted turn with no live run on its queue row.
        SELECT 1 FROM thread.turns a
        WHERE a.settled_at IS NULL AND a.producer IS NOT NULL
          AND ($2::boolean OR a.durable_task_id IS NOT NULL OR NOT EXISTS (
              SELECT 1 FROM thread.turns saved
              WHERE saved.thread_id = a.thread_id AND saved.sequence <= a.sequence
                AND saved.settled_at IS NULL AND saved.durable_task_id IS NULL
                AND saved.durable_task_generation IS NULL
                AND saved.head_checkpoint_id IS NOT NULL
          ))
          AND (a.durable_task_id IS NULL OR EXISTS (
              SELECT 1 FROM fleet.durable_tasks t
              WHERE t.id = a.durable_task_id
                AND t.generation = a.durable_task_generation
                AND t.fleet_id = a.thread_id
                AND t.workspace_id = a.workspace_id
                AND t.status IN ($3, $4)
                AND t.terminal_at IS NULL
                AND t.expires_at > statement_timestamp()
                AND t.used_runs < t.max_runs
                AND t.used_model_nanos < t.max_model_nanos
                AND t.used_running_nanos < t.max_running_nanos
          ))
          AND COALESCE(a.durable_task_id, a.thread_id) NOT IN (SELECT id FROM live)
    ) AS pending
)
SELECT
    probe.pending,
    CASE WHEN probe.pending THEN ARRAY(
        SELECT r.id FROM runner.runners r
        WHERE r.id = ANY($1) AND r.tenant_id IS NOT NULL
          AND NOT EXISTS (
              SELECT 1 FROM fleet.fleets f
              JOIN thread.turns a ON a.thread_id = f.id
              WHERE f.tenant_id = r.tenant_id AND a.settled_at IS NULL
              AND ($2::boolean OR a.durable_task_id IS NOT NULL OR NOT EXISTS (
                  SELECT 1 FROM thread.turns saved
                  WHERE saved.thread_id = a.thread_id AND saved.sequence <= a.sequence
                    AND saved.settled_at IS NULL AND saved.durable_task_id IS NULL
                    AND saved.durable_task_generation IS NULL
                    AND saved.head_checkpoint_id IS NOT NULL
              ))
              AND (a.durable_task_id IS NULL OR EXISTS (
                  SELECT 1 FROM fleet.durable_tasks t
                  WHERE t.id = a.durable_task_id
                    AND t.generation = a.durable_task_generation
                    AND t.fleet_id = a.thread_id
                    AND t.workspace_id = a.workspace_id
                    AND t.status IN ($3, $4)
                    AND t.terminal_at IS NULL
                    AND t.expires_at > statement_timestamp()
                    AND t.used_runs < t.max_runs
                    AND t.used_model_nanos < t.max_model_nanos
                    AND t.used_running_nanos < t.max_running_nanos
              ))
                AND COALESCE(a.durable_task_id, a.thread_id) NOT IN (SELECT id FROM live)
          )
        ORDER BY r.id
    ) ELSE ARRAY[]::uuid[] END AS idle
FROM probe
