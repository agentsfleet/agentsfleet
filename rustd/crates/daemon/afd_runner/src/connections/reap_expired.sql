-- Bulk-reaps up to 64 expired open `runner.connections` rows and all of their active runs
-- in one transaction, meters tail runtime up to `LEAST(checked_at, lease_expires_at)`, stamps
-- `billed_at`, and clears `active_conn_id` on owning threads so work is immediately reassignable.
-- $1 active status · $2 expired status · $3 ms per sec · $4 run nanos per sec ·
-- $5 runtime line kind · $6 max runtime ms
WITH instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
), expired_conns AS MATERIALIZED (
    SELECT c.id, c.runner_id, c.lease_expires_at
    FROM runner.connections c
    CROSS JOIN instant i
    WHERE c.closed_at IS NULL
      AND c.lease_expires_at <= i.checked_at
    ORDER BY c.lease_expires_at ASC, c.id ASC
    LIMIT 64
    FOR UPDATE OF c SKIP LOCKED
), closed_conns AS (
    UPDATE runner.connections c
    SET closed_at = (SELECT checked_at FROM instant),
        updated_at = (SELECT checked_at FROM instant)
    FROM expired_conns e
    WHERE c.id = e.id AND c.closed_at IS NULL
    RETURNING c.id, c.runner_id, e.lease_expires_at
), locked_lanes AS MATERIALIZED (
    SELECT s.id
    FROM exec.lanes s
    WHERE s.active_conn_id IN (SELECT id FROM closed_conns)
       OR EXISTS (
           SELECT 1
           FROM exec.attempts l
           JOIN closed_conns c ON c.id = l.active_conn_id
           WHERE l.lane_id = s.id AND l.status = $1
       )
    ORDER BY s.id ASC
    FOR NO KEY UPDATE OF s SKIP LOCKED
), due_runs AS MATERIALIZED (
    SELECT l.id, l.lane_id, l.runner_id, l.active_conn_id, l.tenant_id, l.workspace_id, l.fleet_id, l.turn_id,
           l.posture, l.provider, l.model, l.created_at, l.last_metered_at,
           GREATEST(l.last_metered_at, LEAST((SELECT checked_at FROM instant), c.lease_expires_at)) AS metered_until
    FROM exec.attempts l
    JOIN closed_conns c ON c.id = l.active_conn_id
    JOIN locked_lanes ll ON ll.id = l.lane_id
    WHERE l.status = $1
    FOR NO KEY UPDATE OF l SKIP LOCKED
), reaped_runs AS (
    UPDATE exec.attempts l
    SET status = $2,
        last_metered_at = d.metered_until,
        settled_at = COALESCE(l.settled_at, (SELECT checked_at FROM instant)),
        billed_at = COALESCE(l.billed_at, (SELECT checked_at FROM instant)),
        updated_at = (SELECT checked_at FROM instant)
    FROM due_runs d
    WHERE l.id = d.id AND l.status = $1
    RETURNING d.id, d.runner_id, d.active_conn_id, d.tenant_id, d.workspace_id, d.fleet_id,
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
         unpriced_token_count, charged_nanos, attempt_opened, event_counted, created_at)
    SELECT uuidv7(), m.id, $5::text,
           GREATEST(0::bigint, (EXTRACT(EPOCH FROM m.last_metered_at - m.created_at) * $3::bigint)::bigint),
           m.tenant_id, m.workspace_id, m.fleet_id, f.name, m.turn_id,
           m.provider, m.model, m.posture, m.metered_until,
           0, 0, 0, 0, 0, 0, m.d_ms, NULL, 0,
           (m.d_ms * $4::bigint + $3::bigint - 1) / $3::bigint,
           (m.last_metered_at = m.created_at), TRUE,
           (SELECT checked_at FROM instant)
    FROM measured m
    LEFT JOIN fleet.fleets f ON f.id = m.fleet_id
    WHERE m.d_ms > 0
    ON CONFLICT (run_id, kind, seq) DO NOTHING
    RETURNING run_id
), settled_holds AS (
    UPDATE billing.credit_holds h
    SET settle_ready = TRUE,
        updated_at = (SELECT checked_at FROM instant)
    FROM reaped_runs r
    WHERE h.attempt_id = r.id AND h.released_at IS NULL
), released_lanes AS (
    UPDATE exec.lanes s
    SET active_conn_id = NULL,
        active_attempt_id = NULL,
        status = $7,
        run_expires_at = (SELECT checked_at FROM instant) - interval '1 millisecond',
        ready_at = (SELECT MIN(i.created_at) FROM exec.inbox i WHERE i.lane_id = s.id),
        updated_at = (SELECT checked_at FROM instant)
    FROM closed_conns c
    JOIN locked_lanes ll ON true
    WHERE s.id = ll.id
      AND s.active_conn_id = c.id
      AND (
          s.active_attempt_id IS NULL
          OR EXISTS (SELECT 1 FROM reaped_runs r WHERE r.id = s.active_attempt_id)
          OR NOT EXISTS (
              SELECT 1 FROM exec.attempts a
              WHERE a.id = s.active_attempt_id AND a.status = $1
          )
      )
    RETURNING s.fleet_id
)
SELECT c.id AS conn_id,
       c.runner_id,
       r.id AS run_id,
       r.fleet_id
FROM closed_conns c
LEFT JOIN reaped_runs r ON r.active_conn_id = c.id
LEFT JOIN billed_lines bl ON bl.run_id = r.id
