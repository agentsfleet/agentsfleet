-- Reaps a bounded batch of overdue connectionless attempts, attempts on closed connections,
-- or durable-task attempts past their slice deadline; meters tail runtime, stamps `billed_at`,
-- releases owning `loops.threads`, and restores `ready_at` when `loops.active_turns` holds waiting work.
-- $1 active status · $2 expired status · $3 ms per sec · $4 run nanos per sec ·
-- $5 runtime line kind · $6 max runtime ms · $7 batch limit · $8 lane status 'idle' ·
-- $9 one run to reap, or NULL for every overdue attempt · $10 lane status before handoff
WITH instant AS MATERIALIZED (
    SELECT statement_timestamp() AS checked_at
), candidates AS MATERIALIZED (
    SELECT l.id, l.thread_id,
           CASE
             WHEN l.active_connection_id IS NULL THEN l.run_expires_at
             WHEN c.closed_at IS NULL THEN COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
             ELSE LEAST(
               c.closed_at,
               c.heartbeat_expires_at,
               COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
             )
           END AS effective_expires_at
    FROM loops.runs l
    LEFT JOIN runner.connections c ON c.id = l.active_connection_id
    WHERE l.status = $1
      AND l.settled_at IS NULL
      AND ($9::uuid IS NULL OR l.id = $9)
      AND (
        (l.active_connection_id IS NULL AND l.run_expires_at <= statement_timestamp())
        OR (l.active_connection_id IS NOT NULL AND (
          c.closed_at IS NOT NULL
          OR (l.durable_task_execution_deadline_at IS NOT NULL
              AND l.durable_task_execution_deadline_at <= statement_timestamp())
        ))
      )
    ORDER BY l.run_expires_at ASC, l.id ASC
    LIMIT $7
), locked_lanes AS MATERIALIZED (
    SELECT s.id, s.status, s.active_run_id
    FROM loops.threads s
    WHERE s.id IN (SELECT thread_id FROM candidates)
    ORDER BY s.id ASC
    FOR NO KEY UPDATE OF s SKIP LOCKED
), due AS MATERIALIZED (
    SELECT (ll.status = $10 AND ll.active_run_id IS NOT DISTINCT FROM l.id) AS unsent,
           l.id, l.thread_id, l.runner_id, l.tenant_id, l.workspace_id, l.fleet_id, l.turn_id,
           l.fencing_token, l.posture, l.provider, l.model, l.created_at, l.last_metered_at,
           GREATEST(l.last_metered_at, LEAST(i.checked_at, c.effective_expires_at)) AS metered_until
    FROM loops.runs l
    JOIN candidates c ON c.id = l.id
    JOIN locked_lanes ll ON ll.id = l.thread_id
    CROSS JOIN instant i
    WHERE l.status = $1
    ORDER BY l.id ASC
    FOR NO KEY UPDATE OF l SKIP LOCKED
), unsent_runs AS (
    DELETE FROM loops.runs l
    USING due d
    WHERE l.id = d.id AND d.unsent AND l.status = $1
    RETURNING d.id, d.thread_id, d.fencing_token, d.runner_id, d.fleet_id
), reaped AS (
    UPDATE loops.runs l
    SET status = $2,
        last_metered_at = d.metered_until,
        settled_at = COALESCE(l.settled_at, (SELECT checked_at FROM instant)),
        billed_at = COALESCE(l.billed_at, (SELECT checked_at FROM instant)),
        updated_at = now()
    FROM due d
    WHERE l.id = d.id AND NOT d.unsent AND l.status = $1
    RETURNING d.id, d.thread_id, d.fencing_token, d.runner_id, d.tenant_id, d.workspace_id, d.fleet_id, d.turn_id,
              d.posture, d.provider, d.model, d.created_at, d.last_metered_at, d.metered_until
), freed AS (
    SELECT thread_id, fencing_token, fleet_id, runner_id FROM reaped
    UNION ALL
    SELECT thread_id, fencing_token, fleet_id, runner_id FROM unsent_runs
), released_lanes AS (
    UPDATE loops.threads s
    SET active_run_id = NULL,
        active_connection_id = NULL,
        status = $8,
        run_expires_at = (SELECT checked_at FROM instant) - interval '1 millisecond',
        ready_at = (SELECT MIN(i.created_at) FROM loops.active_turns i WHERE i.thread_id = s.id),
        updated_at = now()
    FROM freed r
    WHERE s.id = r.thread_id AND s.fencing_token = r.fencing_token
), measured AS MATERIALIZED (
    SELECT r.*,
           LEAST((EXTRACT(EPOCH FROM r.metered_until - r.last_metered_at) * $3::bigint)::bigint,
                 $6::bigint) AS d_ms
    FROM reaped r
), lines AS (
    INSERT INTO billing.usage_events
        (id, run_id, kind, seq, tenant_id, workspace_id, fleet_id, fleet_name, turn_id,
         provider, model, posture, requested_at, input_token_count,
         cached_input_token_count, cache_write_token_count, cache_write_5m_token_count,
         cache_write_1h_token_count, output_token_count, runtime_ms, platform_model_price_id,
         unpriced_token_count, charged_nanos, run_opened, created_at)
    SELECT uuidv7(), m.id, $5::text,
           GREATEST(0::bigint, (EXTRACT(EPOCH FROM m.last_metered_at - m.created_at) * $3::bigint)::bigint),
           m.tenant_id, m.workspace_id, m.fleet_id, f.name, m.turn_id,
           m.provider, m.model, m.posture, m.metered_until,
           0, 0, 0, 0, 0, 0, m.d_ms, NULL, 0,
           (m.d_ms * $4::bigint + $3::bigint - 1) / $3::bigint,
           (m.last_metered_at = m.created_at),
           now()
    FROM measured m
    LEFT JOIN fleet.fleets f ON f.id = m.fleet_id
    WHERE m.d_ms > 0
    ON CONFLICT (run_id, kind, seq) DO NOTHING
)
SELECT r.fleet_id, r.runner_id
FROM freed r
