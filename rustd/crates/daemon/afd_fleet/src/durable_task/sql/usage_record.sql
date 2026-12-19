WITH locked AS MATERIALIZED (
    SELECT l.id AS run_id, l.durable_task_id, l.durable_task_started_at,
           l.durable_task_runtime_accounted_at, l.last_metered_at,
           CASE
             WHEN l.active_connection_id IS NULL THEN l.run_expires_at
             WHEN c.closed_at IS NULL THEN LEAST(
                 c.heartbeat_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
             )
             ELSE LEAST(
                 c.closed_at,
                 c.heartbeat_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
             )
           END AS run_expires_at,
           t.id AS task_id, t.used_model_nanos, t.used_running_nanos
    FROM loops.runs l
    JOIN fleet.tasks t
      ON t.id = l.durable_task_id AND t.fleet_id = l.fleet_id AND t.workspace_id = l.workspace_id
    LEFT JOIN runner.connections c ON c.id = l.active_connection_id
    WHERE l.id = $1 AND l.durable_task_id IS NOT NULL
    FOR UPDATE OF t
), measured AS MATERIALIZED (
    SELECT k.run_id, k.task_id,
           GREATEST(k.durable_task_runtime_accounted_at, LEAST(k.last_metered_at, k.run_expires_at)) AS until,
           (EXTRACT(EPOCH FROM GREATEST(k.durable_task_runtime_accounted_at, LEAST(k.last_metered_at, k.run_expires_at))
               - k.durable_task_runtime_accounted_at) * $3::bigint)::bigint AS running_nanos
    FROM locked k
    WHERE k.durable_task_started_at IS NOT NULL
), cursor AS (
    UPDATE loops.runs l SET durable_task_runtime_accounted_at = m.until, updated_at = now()
    FROM measured m
    WHERE l.id = m.run_id AND m.until > l.durable_task_runtime_accounted_at
    RETURNING l.id
), totals AS MATERIALIZED (
    SELECT k.task_id AS id,
           LEAST(k.used_model_nanos::numeric + $2::numeric, 9223372036854775807::numeric)::bigint AS model_nanos,
           LEAST(k.used_running_nanos::numeric + m.running_nanos::numeric, 9223372036854775807::numeric)::bigint AS running_nanos
    FROM locked k
    JOIN measured m ON m.task_id = k.task_id
    WHERE (SELECT count(*) FROM cursor) >= 0
), updated AS (
    UPDATE fleet.tasks t
    SET used_model_nanos = totals.model_nanos,
        used_running_nanos = totals.running_nanos,
        resource_version = t.resource_version + 1,
        updated_at = now()
    FROM totals WHERE t.id = totals.id
    RETURNING t.status = $4 AS allowed
)
SELECT COALESCE(u.allowed, NOT EXISTS (SELECT 1 FROM locked)) AS allowed
FROM (SELECT 1) AS one
LEFT JOIN updated u ON true
