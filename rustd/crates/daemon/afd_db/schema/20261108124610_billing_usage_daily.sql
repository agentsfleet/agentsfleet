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

-- One statement trigger settles every derived billing table in strict DAG lock order:
-- 1. `billing.usage_daily` (no FKs; `run_count` via `attempt_opened`, non-NULL `fleet_name` kept),
-- 2. `fleet.activity_counters` (`UPDATE`-first via `fleet.apply_activity_counter_deltas`),
-- 3. `billing.wallets` (leaf lock in `tenant_id` order last, out-degree 0, then debited).
-- Rows rejected by `uq_usage_events_run_id_kind_seq` (`ON CONFLICT DO NOTHING`) are omitted from
-- `inserted`, so replayed frames never double-count or double-debit.
CREATE FUNCTION billing.usage_events_settle() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path TO pg_catalog, fleet, billing
    SET timezone TO UTC
AS $$
DECLARE
    v_now           TIMESTAMPTZ(3) := clock_timestamp();
    v_fleet_ids     UUID[];
    v_event_deltas  BIGINT[];
    v_budget_deltas BIGINT[];
    v_updated_ats   TIMESTAMPTZ(3)[];
BEGIN
    IF NOT EXISTS (SELECT 1 FROM inserted) THEN
        RETURN NULL;
    END IF;

    INSERT INTO billing.usage_daily AS d
        (tenant_id, day, fleet_id, model, fleet_name, charged_nanos, input_token_count,
         output_token_count, runtime_ms, line_count, run_count, unpriced_token_count,
         created_at, updated_at)
    SELECT e.tenant_id, e.created_at::date, e.fleet_id, e.model,
           max(e.fleet_name), sum(e.charged_nanos), sum(e.input_token_count),
           sum(e.output_token_count), sum(e.runtime_ms), count(*),
           count(*) FILTER (WHERE e.attempt_opened),
           sum(e.unpriced_token_count), v_now, v_now
      FROM inserted e
     GROUP BY e.tenant_id, e.created_at::date, e.fleet_id, e.model
     ORDER BY e.tenant_id, e.created_at::date, e.fleet_id, e.model
    ON CONFLICT ON CONSTRAINT uq_usage_daily_tenant_id_day_fleet_id_model DO UPDATE
    SET charged_nanos = d.charged_nanos + EXCLUDED.charged_nanos,
        input_token_count = d.input_token_count + EXCLUDED.input_token_count,
        output_token_count = d.output_token_count + EXCLUDED.output_token_count,
        runtime_ms = d.runtime_ms + EXCLUDED.runtime_ms,
        line_count = d.line_count + EXCLUDED.line_count,
        run_count = d.run_count + EXCLUDED.run_count,
        unpriced_token_count = d.unpriced_token_count + EXCLUDED.unpriced_token_count,
        fleet_name = COALESCE(EXCLUDED.fleet_name, d.fleet_name),
        updated_at = EXCLUDED.updated_at;

    WITH fleet_grouped AS (
        SELECT e.fleet_id,
               sum(e.charged_nanos)::bigint AS nanos,
               max(e.created_at) AS latest
          FROM inserted e
         GROUP BY e.fleet_id
    )
    SELECT array_agg(fg.fleet_id ORDER BY fg.fleet_id),
           array_agg(0::bigint ORDER BY fg.fleet_id),
           array_agg(fg.nanos ORDER BY fg.fleet_id),
           array_agg(fg.latest ORDER BY fg.fleet_id)
      INTO v_fleet_ids, v_event_deltas, v_budget_deltas, v_updated_ats
      FROM fleet_grouped fg;

    IF v_fleet_ids IS NOT NULL THEN
        PERFORM fleet.apply_activity_counter_deltas(
            v_fleet_ids, v_event_deltas, v_budget_deltas, v_updated_ats
        );
    END IF;

    PERFORM 1
      FROM billing.wallets w
     WHERE w.tenant_id IN (SELECT e.tenant_id FROM inserted e WHERE e.charged_nanos > 0)
     ORDER BY w.tenant_id
     FOR NO KEY UPDATE OF w;

    v_now := clock_timestamp();

    UPDATE billing.wallets w
       SET balance_nanos = w.balance_nanos - spent.nanos,
           exhausted_at = CASE
               WHEN w.balance_nanos - spent.nanos <= 0 THEN COALESCE(w.exhausted_at, v_now)
               ELSE NULL
           END,
           updated_at = v_now
      FROM (
          SELECT e.tenant_id, sum(e.charged_nanos)::bigint AS nanos
            FROM inserted e
           WHERE e.charged_nanos > 0
           GROUP BY e.tenant_id
      ) spent
     WHERE w.tenant_id = spent.tenant_id;

    RETURN NULL;
END;
$$;

REVOKE ALL ON FUNCTION billing.usage_events_settle() FROM PUBLIC;

CREATE TRIGGER trg_usage_events_settle
    AFTER INSERT ON billing.usage_events REFERENCING NEW TABLE AS inserted
    FOR EACH STATEMENT EXECUTE FUNCTION billing.usage_events_settle();

GRANT SELECT, INSERT, UPDATE ON billing.usage_daily TO api_runtime;
