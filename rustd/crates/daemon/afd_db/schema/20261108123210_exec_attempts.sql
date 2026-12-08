-- One fenced execution attempt handed to one runner for an `exec.lanes` turn.
-- No foreign key to `exec.lanes`, `fleet.fleets`, or `exec.inbox`/`exec.messages`:
-- settled attempts are history that outlives fleet deletion, and fleet deletion
-- removes active attempts explicitly.
CREATE TABLE exec.attempts (
    id                          UUID PRIMARY KEY,
    lane_id                     UUID    NOT NULL,
    runner_id                   UUID    REFERENCES runner.runners (id) ON DELETE SET NULL,
    active_conn_id              UUID    REFERENCES runner.connections (id) ON DELETE SET NULL,
    fleet_id                    UUID    NOT NULL,
    workspace_id                UUID    NOT NULL,
    tenant_id                   UUID    NOT NULL,
    turn_id                     UUID    NOT NULL,
    turn_created_at             TIMESTAMPTZ(3)  NOT NULL,
    posture                     TEXT    NOT NULL,
    provider                    TEXT    NOT NULL,
    model                       TEXT    NOT NULL,
    last_metered_at             TIMESTAMPTZ(3)  NOT NULL,
    fencing_token               BIGINT  NOT NULL,
    run_expires_at              TIMESTAMPTZ(3)  NOT NULL,
    cancel_requested_at         TIMESTAMPTZ(3),
    status                      TEXT    NOT NULL,
    settled_at                  TIMESTAMPTZ(3),
    billed_at                   TIMESTAMPTZ(3),
    created_at                  TIMESTAMPTZ(3)  NOT NULL,
    updated_at                  TIMESTAMPTZ(3)  NOT NULL,
    durable_task_id             UUID,
    decision_snapshot           JSONB,
    durable_task_generation     BIGINT CHECK (durable_task_generation > 0),
    durable_task_stop_generation BIGINT CHECK (durable_task_stop_generation >= 0),
    durable_task_started_at     TIMESTAMPTZ(3),
    durable_task_runtime_accounted_at TIMESTAMPTZ(3),
    durable_task_execution_deadline_at TIMESTAMPTZ(3)
) WITH (fillfactor = 80);

CREATE INDEX idx_attempts_turn_id_fencing_token
    ON exec.attempts (turn_id, fencing_token);

CREATE INDEX idx_attempts_lane_id_status_fencing_token
    ON exec.attempts (lane_id, status, fencing_token DESC);

CREATE INDEX idx_attempts_fleet_id_status_fencing_token
    ON exec.attempts (fleet_id, status, fencing_token DESC);

CREATE INDEX idx_attempts_runner_id_created_at_id
    ON exec.attempts (runner_id, created_at DESC, id DESC);

CREATE INDEX idx_attempts_runner_id_status
    ON exec.attempts (runner_id, status);

CREATE INDEX idx_attempts_runner_id_unbilled
    ON exec.attempts (runner_id)
    WHERE billed_at IS NULL;

CREATE INDEX idx_attempts_runner_id_settled_at_id
    ON exec.attempts (runner_id, settled_at DESC, id DESC)
    WHERE settled_at IS NOT NULL;

CREATE INDEX idx_attempts_active_conn_id
    ON exec.attempts (active_conn_id)
    WHERE active_conn_id IS NOT NULL AND settled_at IS NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON exec.attempts TO api_runtime;

ALTER TABLE exec.lanes ADD CONSTRAINT fk_lanes_active_attempt_id
    FOREIGN KEY (active_attempt_id) REFERENCES exec.attempts (id)
    ON DELETE SET NULL DEFERRABLE INITIALLY DEFERRED;
