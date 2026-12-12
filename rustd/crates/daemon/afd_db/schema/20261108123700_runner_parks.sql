-- Warm parked-sandbox affinity detached from thread execution rows so park updates
-- and heartbeat reconciliations never contend on thread liveness state.
CREATE TABLE runner.parks (
    thread_id  UUID PRIMARY KEY REFERENCES loops.threads(id) ON DELETE CASCADE,
    runner_id  UUID           NOT NULL REFERENCES runner.runners(id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ(3) NOT NULL,
    created_at TIMESTAMPTZ(3) NOT NULL,
    updated_at TIMESTAMPTZ(3) NOT NULL
) WITH (fillfactor = 70);

CREATE INDEX idx_runner_parks_runner_id
    ON runner.parks (runner_id);

GRANT SELECT, INSERT, UPDATE, DELETE ON runner.parks TO api_runtime;
