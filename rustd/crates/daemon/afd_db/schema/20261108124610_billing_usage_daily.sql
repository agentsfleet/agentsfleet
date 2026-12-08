-- Usage and run counts per tenant, UTC day, fleet and model: the report's single rollup,
-- rebuildable from the lines. Keyed by its natural key because every write is an upsert. No
-- foreign keys: money outlives deletion. `fleet_name` keeps the latest non-NULL name carried by a
-- line for the key. A run counts once, on the day of its opening runtime slice.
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

-- One statement trigger settles every derived billing table in fixed lock order:
-- 1. `billing.usage_daily` (with opening-slice `run_count` and non-NULL `fleet_name` preservation),
-- 2. `fleet.activity_counters` (grouped per fleet in `fleet_id` order; purged fleets skipped),
-- 3. `billing.wallets` (locked in `tenant_id` order last, then debited).
-- A line the unique key turned away is not in `inserted`, so a retry adds and charges nothing.
CREATE FUNCTION billing.usage_lines_settle() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path TO pg_catalog, fleet, billing
    SET timezone TO UTC
AS $$
BEGIN
    WITH opening AS (
        SELECT DISTINCT ON (line.run_id) line.id
          FROM inserted line
         WHERE line.runtime_ms > 0
           AND NOT EXISTS (
               SELECT 1 FROM billing.usage_lines u
                WHERE u.run_id = line.run_id
                  AND u.kind = line.kind
                  AND u.seq < line.seq)
         ORDER BY line.run_id, line.seq
    )
    INSERT INTO billing.usage_daily AS d
        (tenant_id, day, fleet_id, model, fleet_name, charged_nanos, input_token_count,
         output_token_count, runtime_ms, line_count, run_count, unpriced_token_count,
         created_at, updated_at)
    SELECT line.tenant_id, line.created_at::date, line.fleet_id, line.model,
           max(line.fleet_name), sum(line.charged_nanos), sum(line.input_token_count),
           sum(line.output_token_count), sum(line.runtime_ms), count(*), count(o.id),
           sum(line.unpriced_token_count), now(), now()
      FROM inserted line
      LEFT JOIN opening o ON o.id = line.id
     GROUP BY line.tenant_id, line.created_at::date, line.fleet_id, line.model
     ORDER BY line.tenant_id, line.created_at::date, line.fleet_id, line.model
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

    INSERT INTO fleet.activity_counters
        (fleet_id, event_count, budget_used_nanos, created_at, updated_at)
    SELECT f.id, 0, grouped.nanos, f.created_at, grouped.latest
      FROM (SELECT line.fleet_id, sum(line.charged_nanos)::bigint AS nanos,
                   max(line.created_at) AS latest
              FROM inserted line
             GROUP BY line.fleet_id) grouped
      JOIN fleet.fleets f ON f.id = grouped.fleet_id
     ORDER BY f.id
    ON CONFLICT (fleet_id) DO UPDATE
       SET budget_used_nanos = fleet.activity_counters.budget_used_nanos
                             + EXCLUDED.budget_used_nanos,
           updated_at = GREATEST(fleet.activity_counters.updated_at, EXCLUDED.updated_at);

    PERFORM 1 FROM billing.wallets w
      WHERE w.tenant_id IN (SELECT line.tenant_id FROM inserted line WHERE line.charged_nanos > 0)
      ORDER BY w.tenant_id FOR NO KEY UPDATE OF w;

    UPDATE billing.wallets w
       SET balance_nanos = w.balance_nanos - spent.nanos, updated_at = now(),
           exhausted_at = CASE WHEN w.balance_nanos - spent.nanos <= 0
                               THEN COALESCE(w.exhausted_at, now()) END
      FROM (SELECT line.tenant_id, sum(line.charged_nanos)::bigint AS nanos FROM inserted line
             WHERE line.charged_nanos > 0 GROUP BY line.tenant_id) spent
     WHERE w.tenant_id = spent.tenant_id;

    RETURN NULL;
END;
$$;

REVOKE ALL ON FUNCTION billing.usage_lines_settle() FROM PUBLIC;

CREATE TRIGGER trg_usage_lines_settle
    AFTER INSERT ON billing.usage_lines REFERENCING NEW TABLE AS inserted
    FOR EACH STATEMENT EXECUTE FUNCTION billing.usage_lines_settle();

GRANT SELECT, INSERT, UPDATE ON billing.usage_daily TO api_runtime;
