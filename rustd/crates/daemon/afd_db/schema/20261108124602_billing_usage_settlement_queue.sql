-- Small insert-and-delete queue of unsettled `billing.usage_events` rows.
-- Claimed with `FOR UPDATE SKIP LOCKED` and deleted inside `billing.settle_usage_events` so
-- `billing.usage_events` stays strictly append-only and never takes updates.
CREATE TABLE billing.usage_settlement_queue (
    event_id    UUID PRIMARY KEY REFERENCES billing.usage_events(id) ON DELETE CASCADE,
    created_at  TIMESTAMPTZ(3) NOT NULL
);

CREATE INDEX idx_usage_settlement_queue_created_at_event_id
    ON billing.usage_settlement_queue (created_at ASC, event_id ASC);

CREATE FUNCTION billing.usage_settlement_queue_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'usage_settlement_queue is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_usage_settlement_queue_refuse_update
    BEFORE UPDATE ON billing.usage_settlement_queue
    FOR EACH ROW EXECUTE FUNCTION billing.usage_settlement_queue_refuse_update();

-- Statement-level enqueue takes zero wallet, daily, or counter locks on usage write.
CREATE FUNCTION billing.usage_events_enqueue_settlement() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path TO pg_catalog, billing
AS $$
BEGIN
    INSERT INTO billing.usage_settlement_queue (event_id, created_at)
    SELECT e.id, clock_timestamp()
      FROM inserted e
    ON CONFLICT (event_id) DO NOTHING;
    RETURN NULL;
END;
$$;

REVOKE ALL ON FUNCTION billing.usage_events_enqueue_settlement() FROM PUBLIC;

CREATE TRIGGER trg_usage_events_enqueue
    AFTER INSERT ON billing.usage_events REFERENCING NEW TABLE AS inserted
    FOR EACH STATEMENT EXECUTE FUNCTION billing.usage_events_enqueue_settlement();

GRANT SELECT, INSERT, DELETE ON billing.usage_settlement_queue TO api_runtime;
