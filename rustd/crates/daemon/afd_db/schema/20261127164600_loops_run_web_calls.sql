-- Each committed increment permits one upstream request. A daemon that dies
-- between commit and send leaves an unused reservation counted here.
--
-- A row is one call's dispatches to one vendor. `idempotency_key` is the digest of
-- the run's turn, the operation and the call as every run of the turn asks it
-- (`afd_fleet::run::effect`), so a replacement run asking what a dead run of
-- the turn already answered reads `response` and dispatches nothing; that
-- replacement's row counts zero.
--
-- Keyed by its natural key (SQL-ID's exception): a row exists once per run,
-- call number, vendor and operation, statements address it by that key or
-- its effect key, and no table references it.
CREATE TABLE loops.run_web_calls (
    run_id      UUID NOT NULL REFERENCES loops.runs(id) ON DELETE CASCADE,
    call_number BIGINT NOT NULL CHECK (call_number > 0),
    vendor      TEXT NOT NULL,
    operation   TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    call_count  BIGINT NOT NULL CHECK (call_count >= 0),
    -- The vendor's validated answer, once one arrived.
    response    JSONB,
    created_at  TIMESTAMPTZ(3) NOT NULL,
    updated_at  TIMESTAMPTZ(3) NOT NULL,
    PRIMARY KEY (run_id, call_number, vendor, operation)
);

-- A call's receipt is found by its key.
CREATE INDEX idx_run_web_calls_idempotency_key ON loops.run_web_calls (idempotency_key);

GRANT SELECT, INSERT, UPDATE ON loops.run_web_calls TO api_runtime;
