-- One priced provider request or runtime slice, charged by the statement that writes it
-- (`billing.usage_lines_settle` in `20261108124610_billing_usage_daily.sql`). No foreign keys: a
-- line outlives what it names, so references are opaque and `fleet_name` is the name at write
-- time. Amounts are nanodollars. Every line belongs to a fleet run (`run_id`).
CREATE TABLE billing.usage_lines (
    id                          UUID   PRIMARY KEY,
    run_id                      UUID   NOT NULL,
    kind                        TEXT   NOT NULL,
    seq                         BIGINT NOT NULL,
    tenant_id                   UUID   NOT NULL,
    workspace_id                UUID   NOT NULL,
    fleet_id                    UUID   NOT NULL,
    fleet_name                  TEXT,
    turn_id                     UUID,
    provider                    TEXT   NOT NULL,
    model                       TEXT   NOT NULL,
    posture                     TEXT   NOT NULL,
    requested_at                TIMESTAMPTZ(3) NOT NULL,
    input_token_count           BIGINT NOT NULL,
    cached_input_token_count    BIGINT NOT NULL,
    cache_write_token_count     BIGINT NOT NULL,
    cache_write_5m_token_count  BIGINT NOT NULL,
    cache_write_1h_token_count  BIGINT NOT NULL,
    output_token_count          BIGINT NOT NULL,
    runtime_ms                  BIGINT NOT NULL,
    -- NULL when no catalogue price covered the request; `unpriced_token_count` keeps those
    -- tokens visible rather than free.
    platform_model_price_id     UUID,
    unpriced_token_count        BIGINT NOT NULL,
    charged_nanos               BIGINT NOT NULL,
    created_at                  TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_usage_lines_run_id_kind_seq UNIQUE (run_id, kind, seq),
    CONSTRAINT ck_usage_lines_non_negative
        CHECK (seq >= 0 AND input_token_count >= 0 AND cached_input_token_count >= 0
            AND cache_write_token_count >= 0 AND cache_write_5m_token_count >= 0
            AND cache_write_1h_token_count >= 0 AND output_token_count >= 0
            AND runtime_ms >= 0 AND unpriced_token_count >= 0 AND charged_nanos >= 0)
);

CREATE INDEX idx_usage_lines_tenant_id_created_at_id
    ON billing.usage_lines (tenant_id, created_at DESC, id DESC);

-- INCLUDE lets a turn's cost be summed without visiting the table.
CREATE INDEX idx_usage_lines_fleet_id_turn_id
    ON billing.usage_lines (fleet_id, turn_id) INCLUDE (charged_nanos);

CREATE FUNCTION billing.usage_lines_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'usage_lines is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_usage_lines_refuse_update
    BEFORE UPDATE ON billing.usage_lines
    FOR EACH ROW EXECUTE FUNCTION billing.usage_lines_refuse_update();

GRANT SELECT, INSERT ON billing.usage_lines TO api_runtime;
