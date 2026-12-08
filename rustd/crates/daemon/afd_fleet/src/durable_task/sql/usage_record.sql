WITH locked AS MATERIALIZED (
    SELECT l.id AS run_id, l.durable_task_id, l.durable_task_started_at,
           l.durable_task_runtime_accounted_at, l.last_metered_at,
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
           END AS run_expires_at,
           t.id AS task_id, t.fleet_id, t.workspace_id, t.title, t.reply_provider, t.reply_address,
           t.used_model_nanos, t.max_model_nanos,
           t.used_running_nanos, t.max_running_nanos, t.terminal_at, t.expires_at
    FROM exec.attempts l
    JOIN fleet.durable_tasks t
      ON t.id = l.durable_task_id AND t.fleet_id = l.fleet_id AND t.workspace_id = l.workspace_id
    LEFT JOIN runner.connections c ON c.id = l.active_conn_id
    WHERE l.id = $1 AND l.durable_task_id IS NOT NULL
    FOR UPDATE OF t
), measured AS MATERIALIZED (
    SELECT k.run_id, k.task_id, clock_timestamp() AS checked_at,
           GREATEST(k.durable_task_runtime_accounted_at, LEAST(k.last_metered_at, k.run_expires_at)) AS until,
           (EXTRACT(EPOCH FROM GREATEST(k.durable_task_runtime_accounted_at, LEAST(k.last_metered_at, k.run_expires_at))
               - k.durable_task_runtime_accounted_at) * $3::bigint)::bigint AS running_nanos
    FROM locked k
    WHERE k.durable_task_started_at IS NOT NULL
), cursor AS (
    UPDATE exec.attempts l SET durable_task_runtime_accounted_at = m.until, updated_at = now()
    FROM measured m
    WHERE l.id = m.run_id AND m.until > l.durable_task_runtime_accounted_at
    RETURNING l.id
), totals AS MATERIALIZED (
    SELECT k.task_id AS id, m.checked_at,
           k.used_model_nanos + $2 AS model_nanos,
           k.used_running_nanos + m.running_nanos AS running_nanos,
           k.terminal_at IS NULL AND (
               k.used_model_nanos + $2 >= k.max_model_nanos
               OR k.used_running_nanos + m.running_nanos >= k.max_running_nanos
               OR k.expires_at <= m.checked_at
           ) AS stop
    FROM locked k
    JOIN measured m ON m.task_id = k.task_id
    WHERE (SELECT count(*) FROM cursor) >= 0
), updated AS (
    UPDATE fleet.durable_tasks t
    SET used_model_nanos = totals.model_nanos,
        used_running_nanos = totals.running_nanos,
        status = CASE WHEN totals.stop THEN $4 ELSE t.status END,
        terminal_at = CASE WHEN totals.stop THEN totals.checked_at ELSE t.terminal_at END,
        generation = t.generation + totals.stop::integer,
        stop_generation = t.stop_generation + totals.stop::integer,
        resource_version = t.resource_version + 1,
        checkpoint_cleanup_at = CASE WHEN totals.stop THEN totals.checked_at ELSE t.checkpoint_cleanup_at END,
        updated_at = now()
    FROM totals WHERE t.id = totals.id
    RETURNING t.status = $5 AND NOT totals.stop AS allowed,
              totals.stop AS exhausted,
              t.id AS durable_task_id,
              t.fleet_id,
              t.workspace_id,
              t.generation,
              t.title,
              t.reply_provider,
              t.reply_address
)
SELECT COALESCE(u.allowed, NOT EXISTS (SELECT 1 FROM locked)) AS allowed,
       COALESCE(u.exhausted, false) AS exhausted,
       u.durable_task_id,
       u.fleet_id,
       u.workspace_id,
       u.generation,
       u.title,
       u.reply_provider,
       u.reply_address
FROM (SELECT 1) AS one
LEFT JOIN updated u ON true
