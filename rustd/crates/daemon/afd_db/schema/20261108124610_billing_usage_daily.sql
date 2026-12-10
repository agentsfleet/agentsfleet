-- Usage and run counts per tenant, UTC day, fleet and model: the report's single rollup,
-- rebuildable from `billing.usage_events`. Keyed by its natural key because every write is an
-- upsert. No foreign keys: money outlives deletion. `fleet_name` keeps the latest non-NULL name
-- carried by a usage event for the key. A run counts once via `attempt_opened`.
CREATE TABLE billing.usage_daily (
    tenant_id             UUID   NOT NULL,
    day                   DATE   NOT NULL,
    fleet_id              UUID,
    model                 TEXT   NOT NULL,
    fleet_name            TEXT,
    charged_nanos         BIGINT NOT NULL,
    input_token_count     BIGINT NOT NULL,
    output_token_count    BIGINT NOT NULL,
    runtime_ms            BIGINT NOT NULL,
    line_count            BIGINT NOT NULL,
    run_count             BIGINT NOT NULL,
    unpriced_token_count  BIGINT NOT NULL,
    created_at            TIMESTAMPTZ(3) NOT NULL,
    updated_at            TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_usage_daily_tenant_id_day_fleet_id_model
        UNIQUE NULLS NOT DISTINCT (tenant_id, day, fleet_id, model),
    CONSTRAINT ck_usage_daily_non_negative
        CHECK (charged_nanos >= 0 AND input_token_count >= 0 AND output_token_count >= 0
            AND runtime_ms >= 0 AND line_count > 0 AND run_count >= 0
            AND unpriced_token_count >= 0)
) WITH (fillfactor = 70);

-- Asynchronous batched settlement procedure (`SECURITY DEFINER`) replacing synchronous insert
-- triggers. Claims up to `p_limit` rows from `billing.usage_settlement_queue` (`SKIP LOCKED`),
-- settles `billing.usage_daily`, `fleet.activity_counters`, expired/depleted tranches and holds,
-- and `billing.wallets` in fixed lock order without mutating `billing.usage_events` or creating
-- temporary tables.
CREATE FUNCTION billing.settle_usage_events(
    p_limit     INTEGER,
    p_high_tier TEXT,
    p_mid_tier  TEXT
) RETURNS TABLE (
    settled_events        BIGINT,
    oldest_created_at     TIMESTAMPTZ(3),
    expired_high_tranches BIGINT,
    expired_mid_tranches  BIGINT,
    released_holds        BIGINT
)
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path TO pg_catalog, fleet, billing
    SET timezone TO UTC
AS $$
DECLARE
    v_now            TIMESTAMPTZ(3) := clock_timestamp();
    v_settled_count  BIGINT := 0;
    v_oldest         TIMESTAMPTZ(3);
    v_high_tranches  BIGINT := 0;
    v_mid_tranches   BIGINT := 0;
    v_holds          BIGINT := 0;
    v_fleet_ids      UUID[];
    v_event_deltas   BIGINT[];
    v_budget_deltas  BIGINT[];
    v_updated_ats    TIMESTAMPTZ(3)[];
BEGIN
    WITH claimed AS (
        SELECT q.event_id, q.created_at AS enqueued_at
          FROM billing.usage_settlement_queue q
         ORDER BY q.created_at ASC, q.event_id ASC
         LIMIT GREATEST(p_limit, 0)
         FOR UPDATE OF q SKIP LOCKED
    ), removed AS (
        DELETE FROM billing.usage_settlement_queue q
        USING claimed c
        WHERE q.event_id = c.event_id
        RETURNING q.event_id, c.enqueued_at
    ), batch AS MATERIALIZED (
        SELECT e.id, e.tenant_id, e.fleet_id, e.fleet_name, e.model, e.charged_nanos,
               e.input_token_count, e.output_token_count, e.runtime_ms, e.unpriced_token_count,
               e.attempt_opened, e.event_counted, e.created_at, r.enqueued_at
          FROM removed r
          JOIN billing.usage_events e ON e.id = r.event_id
    ), daily AS (
        INSERT INTO billing.usage_daily AS d
            (tenant_id, day, fleet_id, model, fleet_name, charged_nanos, input_token_count,
             output_token_count, runtime_ms, line_count, run_count, unpriced_token_count,
             created_at, updated_at)
        SELECT b.tenant_id, b.created_at::date, b.fleet_id, b.model,
               max(b.fleet_name), sum(b.charged_nanos), sum(b.input_token_count),
               sum(b.output_token_count), sum(b.runtime_ms), count(*),
               count(*) FILTER (WHERE b.attempt_opened),
               sum(b.unpriced_token_count), v_now, v_now
          FROM batch b
         GROUP BY b.tenant_id, b.created_at::date, b.fleet_id, b.model
         ORDER BY b.tenant_id, b.created_at::date, b.fleet_id, b.model
        ON CONFLICT ON CONSTRAINT uq_usage_daily_tenant_id_day_fleet_id_model DO UPDATE
        SET charged_nanos = d.charged_nanos + EXCLUDED.charged_nanos,
            input_token_count = d.input_token_count + EXCLUDED.input_token_count,
            output_token_count = d.output_token_count + EXCLUDED.output_token_count,
            runtime_ms = d.runtime_ms + EXCLUDED.runtime_ms,
            line_count = d.line_count + EXCLUDED.line_count,
            run_count = d.run_count + EXCLUDED.run_count,
            unpriced_token_count = d.unpriced_token_count + EXCLUDED.unpriced_token_count,
            fleet_name = COALESCE(EXCLUDED.fleet_name, d.fleet_name),
            updated_at = EXCLUDED.updated_at
    ), fleet_grouped AS MATERIALIZED (
        SELECT b.fleet_id,
               count(*) FILTER (WHERE b.attempt_opened AND NOT b.event_counted)::bigint AS events,
               sum(b.charged_nanos)::bigint AS nanos,
               max(b.created_at) AS latest
          FROM batch b
         GROUP BY b.fleet_id
    ), due_tranches AS (
        SELECT t.id
          FROM billing.credit_tranches t
         WHERE t.released_at IS NULL
           AND (
               t.expires_at <= v_now
               OR (
                   t.depleted_at IS NOT NULL
                   AND NOT EXISTS (
                       SELECT 1
                         FROM billing.usage_settlement_queue q
                         JOIN billing.usage_events ue ON ue.id = q.event_id
                        WHERE ue.tenant_id = t.tenant_id
                          AND q.created_at <= t.depleted_at
                          AND q.event_id NOT IN (SELECT id FROM batch)
                   )
               )
           )
         ORDER BY t.id
         FOR UPDATE OF t SKIP LOCKED
    ), closed_tranches AS (
        UPDATE billing.credit_tranches t
           SET released_at = v_now,
               updated_at = v_now
          FROM due_tranches dt
         WHERE t.id = dt.id
         RETURNING t.tenant_id, t.tier, t.leased_nanos
    ), due_holds AS (
        SELECT h.id
          FROM billing.credit_holds h
         WHERE h.released_at IS NULL
           AND (
               h.expires_at <= v_now
               OR (
                   h.settle_ready
                   AND NOT EXISTS (
                       SELECT 1
                         FROM billing.usage_settlement_queue q
                         JOIN billing.usage_events ue ON ue.id = q.event_id
                        WHERE ue.run_id = h.attempt_id
                          AND q.event_id NOT IN (SELECT id FROM batch)
                   )
               )
           )
         ORDER BY h.id
         FOR UPDATE OF h SKIP LOCKED
    ), closed_holds AS (
        UPDATE billing.credit_holds h
           SET released_at = v_now,
               updated_at = v_now
          FROM due_holds dh
         WHERE h.id = dh.id
         RETURNING h.tenant_id, h.held_nanos
    ), deltas AS MATERIALIZED (
        SELECT tenant_id,
               sum(spent_nanos)::bigint AS spent_nanos,
               sum(released_nanos)::bigint AS released_nanos
          FROM (
              SELECT b.tenant_id, b.charged_nanos AS spent_nanos, 0::bigint AS released_nanos
                FROM batch b
               WHERE b.charged_nanos > 0
              UNION ALL
              SELECT ct.tenant_id, 0::bigint AS spent_nanos, ct.leased_nanos AS released_nanos
                FROM closed_tranches ct
              UNION ALL
              SELECT ch.tenant_id, 0::bigint AS spent_nanos, ch.held_nanos AS released_nanos
                FROM closed_holds ch
          ) combined
         GROUP BY tenant_id
    ), locked_wallets AS (
        SELECT w.tenant_id
          FROM billing.wallets w
          JOIN deltas d ON d.tenant_id = w.tenant_id
         ORDER BY w.tenant_id
         FOR NO KEY UPDATE OF w
    ), debited AS (
        UPDATE billing.wallets w
           SET balance_nanos = w.balance_nanos - d.spent_nanos,
               reserved_nanos = GREATEST(0::bigint, w.reserved_nanos - d.released_nanos),
               exhausted_at = CASE
                   WHEN d.spent_nanos > 0 THEN
                       CASE WHEN w.balance_nanos - d.spent_nanos <= 0
                            THEN COALESCE(w.exhausted_at, v_now)
                            ELSE NULL
                       END
                   ELSE w.exhausted_at
               END,
               updated_at = v_now
          FROM deltas d
          JOIN locked_wallets lw ON lw.tenant_id = d.tenant_id
         WHERE w.tenant_id = d.tenant_id
         RETURNING w.tenant_id
    )
    SELECT (SELECT count(*)::bigint FROM batch),
           (SELECT min(enqueued_at) FROM batch),
           (SELECT count(*) FILTER (WHERE tier = p_high_tier)::bigint FROM closed_tranches),
           (SELECT count(*) FILTER (WHERE tier = p_mid_tier)::bigint FROM closed_tranches),
           (SELECT count(*)::bigint FROM closed_holds),
           (SELECT array_agg(fg.fleet_id ORDER BY fg.fleet_id) FROM fleet_grouped fg),
           (SELECT array_agg(fg.events ORDER BY fg.fleet_id) FROM fleet_grouped fg),
           (SELECT array_agg(fg.nanos ORDER BY fg.fleet_id) FROM fleet_grouped fg),
           (SELECT array_agg(fg.latest ORDER BY fg.fleet_id) FROM fleet_grouped fg)
      INTO v_settled_count, v_oldest, v_high_tranches, v_mid_tranches, v_holds,
           v_fleet_ids, v_event_deltas, v_budget_deltas, v_updated_ats;

    IF v_fleet_ids IS NOT NULL THEN
        PERFORM fleet.apply_activity_counter_deltas(
            v_fleet_ids, v_event_deltas, v_budget_deltas, v_updated_ats
        );
    END IF;

    RETURN QUERY SELECT v_settled_count, v_oldest, v_high_tranches, v_mid_tranches, v_holds;
END;
$$;

REVOKE ALL ON FUNCTION billing.settle_usage_events(INTEGER, TEXT, TEXT) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION billing.settle_usage_events(INTEGER, TEXT, TEXT) TO api_runtime;

GRANT SELECT, INSERT, UPDATE ON billing.usage_daily TO api_runtime;
