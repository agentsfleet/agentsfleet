-- Clean restart closes superseded connections. A confirmed reconnect keeps
-- its connection and every attempt the host still holds. A frame lost before
-- registration must not keep accumulating runtime on unrelated heartbeats.
-- $9 complete Hello.running on resume (NULL on restart), $10 confirmed
-- heartbeat expiry, $11 runner, $12 confirmed placement revision. An ordinary heartbeat is never a census.
-- $1 active status · $2 expired status · $3 ms per sec · $4 run nanos per sec ·
-- $5 runtime line kind · $6 max runtime ms · $7 superseded connection ids · $8 ready status
WITH host AS MATERIALIZED (
    SELECT r.connection_id
    FROM runner.runners r
    WHERE $9::uuid[] IS NOT NULL AND r.id = $11 AND r.run_version = $12
    FOR UPDATE OF r
), locked_resume AS MATERIALIZED (
    SELECT c.id, c.runner_id, c.updated_at AS bound_at, c.heartbeat_expires_at
    FROM runner.connections c
    JOIN host h ON h.connection_id = c.id
    WHERE $9::uuid[] IS NOT NULL
      AND c.id = ANY($7::uuid[]) AND c.runner_id = $11
      AND c.closed_at IS NULL AND c.heartbeat_expires_at = $10
    FOR NO KEY UPDATE OF c
), instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM locked_resume) locked
), restarted AS (
    UPDATE runner.connections c
    SET closed_at = COALESCE(c.closed_at, (SELECT checked_at FROM instant)),
        updated_at = (SELECT checked_at FROM instant)
    WHERE $9::uuid[] IS NULL AND c.id = ANY($7::uuid[])
    RETURNING c.id, c.runner_id, LEAST(c.heartbeat_expires_at, c.closed_at) AS bound_at
), resumed AS MATERIALIZED (
    SELECT id, runner_id, bound_at FROM locked_resume
    WHERE heartbeat_expires_at > (SELECT checked_at FROM instant)
), owners AS MATERIALIZED (
    SELECT id, runner_id, bound_at FROM restarted
    UNION ALL
    SELECT id, runner_id, bound_at FROM resumed
), locked_lanes AS MATERIALIZED (
    SELECT s.id, s.status, s.active_run_id
    FROM loops.threads s
    -- A run can outlive the lane's connection pointer. Form both key sets once
    -- so Postgres can combine the lane connection and primary key indexes.
    WHERE s.active_connection_id = ANY(ARRAY(SELECT id FROM owners))
       OR s.id = ANY(ARRAY(
           SELECT l.thread_id
           FROM loops.runs l
           JOIN owners c ON c.id = l.active_connection_id
           WHERE l.status = $1 AND l.settled_at IS NULL
             AND ($9::uuid[] IS NULL OR (l.id <> ALL($9) AND l.created_at <= c.bound_at))
       ))
    ORDER BY s.id ASC
    FOR NO KEY UPDATE OF s
), due_runs AS MATERIALIZED (
    SELECT (ll.status = $13 AND ll.active_run_id IS NOT DISTINCT FROM l.id) AS unsent,
           l.id, l.thread_id, l.runner_id, l.active_connection_id, l.tenant_id, l.workspace_id, l.fleet_id, l.turn_id,
           l.posture, l.provider, l.model, l.created_at, l.last_metered_at,
           GREATEST(l.last_metered_at,
                    LEAST(c.bound_at, l.durable_task_execution_deadline_at)) AS metered_until
    FROM loops.runs l
    JOIN owners c ON c.id = l.active_connection_id
    JOIN locked_lanes ll ON ll.id = l.thread_id
    WHERE l.status = $1 AND l.settled_at IS NULL
      AND ($9::uuid[] IS NULL OR (l.id <> ALL($9) AND l.created_at <= c.bound_at))
    ORDER BY l.id ASC
    FOR NO KEY UPDATE OF l
), unsent_runs AS (
    -- The writer never owned this attempt. As in release_unsent, remove its
    -- row so the queued turn incurs no runtime charge or retry debit.
    DELETE FROM loops.runs l
    USING due_runs d
    WHERE l.id = d.id AND d.unsent AND l.status = $1
    RETURNING d.id, d.active_connection_id, d.runner_id, d.fleet_id
), reaped_runs AS (
    UPDATE loops.runs l
    SET status = $2,
        last_metered_at = d.metered_until,
        settled_at = COALESCE(l.settled_at, (SELECT checked_at FROM instant)),
        billed_at = COALESCE(l.billed_at, (SELECT checked_at FROM instant)),
        updated_at = (SELECT checked_at FROM instant)
    FROM due_runs d
    WHERE l.id = d.id AND NOT d.unsent AND l.status = $1
    RETURNING d.id, d.runner_id, d.active_connection_id, d.tenant_id, d.workspace_id, d.fleet_id,
              d.turn_id, d.posture, d.provider, d.model, d.created_at, d.last_metered_at,
              d.metered_until
), measured AS MATERIALIZED (
    SELECT r.*,
           LEAST((EXTRACT(EPOCH FROM r.metered_until - r.last_metered_at) * $3::bigint)::bigint,
                 $6::bigint) AS d_ms
    FROM reaped_runs r
), billed_lines AS (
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
           trunc((m.d_ms::numeric * $4::numeric + $3::numeric - 1) / $3::numeric)::bigint,
           (m.last_metered_at = m.created_at),
           (SELECT checked_at FROM instant)
    FROM measured m
    LEFT JOIN fleet.fleets f ON f.id = m.fleet_id
    WHERE m.d_ms > 0
    ON CONFLICT (run_id, kind, seq) DO NOTHING
    RETURNING run_id
), released_lanes AS (
    UPDATE loops.threads s
    SET active_connection_id = NULL,
        active_run_id = NULL,
        status = $8,
        run_expires_at = (SELECT checked_at FROM instant) - interval '1 millisecond',
        ready_at = (SELECT MIN(i.created_at) FROM loops.active_turns i WHERE i.thread_id = s.id),
        updated_at = (SELECT checked_at FROM instant)
    FROM owners c
    JOIN locked_lanes ll ON true
    WHERE s.id = ll.id
      AND s.active_connection_id = c.id
      -- A connection can also break after claiming a lane but before
      -- issuing its run. The new stream cannot claim until this query returns.
      AND ($9::uuid[] IS NULL
           OR s.active_run_id IS NULL
           OR EXISTS (SELECT 1 FROM unsent_runs u WHERE u.id = s.active_run_id)
           OR EXISTS (
               SELECT 1 FROM reaped_runs r
               WHERE r.id = s.active_run_id AND r.active_connection_id = c.id
           ))
      AND (
          s.active_run_id IS NULL
          OR EXISTS (SELECT 1 FROM unsent_runs u WHERE u.id = s.active_run_id)
          OR EXISTS (SELECT 1 FROM reaped_runs r WHERE r.id = s.active_run_id)
          OR NOT EXISTS (
              SELECT 1 FROM loops.runs a
              WHERE a.id = s.active_run_id AND a.status = $1
          )
      )
    RETURNING c.id AS conn_id, c.runner_id, s.fleet_id
)
SELECT c.id AS conn_id,
       c.runner_id,
       r.id AS run_id,
       r.fleet_id
FROM owners c
LEFT JOIN reaped_runs r ON r.active_connection_id = c.id
LEFT JOIN billed_lines bl ON bl.run_id = r.id
UNION ALL
SELECT u.active_connection_id, u.runner_id, u.id, u.fleet_id FROM unsent_runs u
UNION ALL
SELECT rl.conn_id,
       rl.runner_id,
       NULL::uuid AS run_id,
       rl.fleet_id
FROM released_lanes rl
