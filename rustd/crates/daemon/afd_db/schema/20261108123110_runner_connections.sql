-- Active physical host connection heartbeats. Steady-state runner liveness updates only
-- `heartbeat_expires_at` and `worker_credits` here every 15 seconds; omitting both columns
-- from the active partial index keeps every heartbeat a heap-only tuple (HOT) update.
CREATE TABLE runner.connections (
    id               UUID PRIMARY KEY,
    runner_id        UUID           NOT NULL REFERENCES runner.runners(id) ON DELETE CASCADE,
    heartbeat_expires_at TIMESTAMPTZ(3) NOT NULL,
    worker_credits   INTEGER        NOT NULL,
    closed_at        TIMESTAMPTZ(3),
    created_at       TIMESTAMPTZ(3) NOT NULL,
    updated_at       TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT ck_runner_connections_worker_credits CHECK (worker_credits >= 0)
) WITH (fillfactor = 50);

-- Active open connections per runner; serves reconnect lookup and expired-connection reaping
-- without blocking HOT updates on `heartbeat_expires_at` or `worker_credits`.
CREATE INDEX idx_runner_connections_runner_active
    ON runner.connections (runner_id)
    WHERE closed_at IS NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON runner.connections TO api_runtime;
