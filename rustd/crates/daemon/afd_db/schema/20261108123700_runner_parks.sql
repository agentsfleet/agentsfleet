-- Warm parked-sandbox affinity detached from thread/lane execution rows so park updates
-- and heartbeat reconciliations never contend on lane liveness state.
CREATE TABLE runner.parks (
    lane_id    UUID PRIMARY KEY REFERENCES thread.threads(id) ON DELETE CASCADE,
    runner_id  UUID           NOT NULL REFERENCES runner.runners(id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ(3) NOT NULL,
    created_at TIMESTAMPTZ(3) NOT NULL,
    updated_at TIMESTAMPTZ(3) NOT NULL
) WITH (fillfactor = 70);

CREATE INDEX idx_runner_parks_runner_id
    ON runner.parks (runner_id);

GRANT SELECT, INSERT, UPDATE, DELETE ON runner.parks TO api_runtime;
