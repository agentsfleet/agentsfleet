-- Strictly append-only ledger of priced provider requests and runtime slices, settled
-- asynchronously through `billing.usage_settlement_queue` and `billing.settle_usage_events`.
-- No foreign keys: a usage event outlives what it names, so references are opaque and
-- `fleet_name` is the name at write time. Amounts are nanodollars.
CREATE TABLE billing.usage_events (
    id                          UUID    PRIMARY KEY,
    run_id                      UUID    NOT NULL,
    kind                        TEXT    NOT NULL,
    seq                         BIGINT  NOT NULL,
    tenant_id                   UUID    NOT NULL,
    workspace_id                UUID    NOT NULL,
    fleet_id                    UUID    NOT NULL,
    fleet_name                  TEXT,
    turn_id                     UUID,
    provider                    TEXT    NOT NULL,
    model                       TEXT    NOT NULL,
    posture                     TEXT    NOT NULL,
    requested_at                TIMESTAMPTZ(3) NOT NULL,
    input_token_count           BIGINT  NOT NULL,
    cached_input_token_count    BIGINT  NOT NULL,
    cache_write_token_count     BIGINT  NOT NULL,
    cache_write_5m_token_count  BIGINT  NOT NULL,
    cache_write_1h_token_count  BIGINT  NOT NULL,
    output_token_count          BIGINT  NOT NULL,
    runtime_ms                  BIGINT  NOT NULL,
    -- NULL when no catalogue price covered the request; `unpriced_token_count` keeps those
    -- tokens visible rather than free.
    platform_model_price_id     UUID,
    unpriced_token_count        BIGINT  NOT NULL,
    charged_nanos               BIGINT  NOT NULL,
    -- Marks the one opening event of an attempt so the async settler counts `run_count` without
    -- scanning history. `event_counted` marks rows whose fleet turn was already counted synchronously.
    attempt_opened              BOOLEAN NOT NULL DEFAULT FALSE,
    event_counted               BOOLEAN NOT NULL DEFAULT FALSE,
    created_at                  TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_usage_events_run_id_kind_seq UNIQUE (run_id, kind, seq),
    CONSTRAINT ck_usage_events_non_negative
        CHECK (seq >= 0 AND input_token_count >= 0 AND cached_input_token_count >= 0
            AND cache_write_token_count >= 0 AND cache_write_5m_token_count >= 0
            AND cache_write_1h_token_count >= 0 AND output_token_count >= 0
            AND runtime_ms >= 0 AND unpriced_token_count >= 0 AND charged_nanos >= 0)
);

CREATE INDEX idx_usage_events_tenant_id_created_at_id
    ON billing.usage_events (tenant_id, created_at DESC, id DESC);

-- INCLUDE lets a turn's cost be summed without visiting the table.
CREATE INDEX idx_usage_events_fleet_id_turn_id
    ON billing.usage_events (fleet_id, turn_id) INCLUDE (charged_nanos);

CREATE FUNCTION billing.usage_events_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'usage_events is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_usage_events_refuse_update
    BEFORE UPDATE ON billing.usage_events
    FOR EACH ROW EXECUTE FUNCTION billing.usage_events_refuse_update();

GRANT SELECT, INSERT ON billing.usage_events TO api_runtime;
