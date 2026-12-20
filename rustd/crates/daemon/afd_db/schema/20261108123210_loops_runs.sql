-- One fenced execution run handed to one runner for an `loops.threads` turn.
-- No foreign key to `loops.threads`, `fleet.fleets`, or `loops.active_turns`/`loops.done_turns`:
-- settled runs are history that outlives fleet deletion, and fleet deletion
-- removes active runs explicitly.
CREATE TABLE loops.runs (
    id                                  UUID PRIMARY KEY,
    thread_id                           UUID    NOT NULL,
    runner_id                           UUID    REFERENCES runner.runners (id) ON DELETE SET NULL,
    active_connection_id                UUID    REFERENCES runner.connections (id) ON DELETE SET NULL,
    fleet_id                            UUID    NOT NULL,
    workspace_id                        UUID    NOT NULL,
    tenant_id                           UUID    NOT NULL,
    turn_id                             UUID    NOT NULL,
    turn_created_at                     TIMESTAMPTZ(3)  NOT NULL,
    posture                             TEXT    NOT NULL,
    provider                            TEXT    NOT NULL,
    model                               TEXT    NOT NULL,
    last_metered_at                     TIMESTAMPTZ(3)  NOT NULL,
    fencing_token                       BIGINT  NOT NULL,
    run_expires_at                      TIMESTAMPTZ(3)  NOT NULL,
    cancel_requested_at                 TIMESTAMPTZ(3),
    status                              TEXT    NOT NULL,
    settled_at                          TIMESTAMPTZ(3),
    billed_at                           TIMESTAMPTZ(3),
    created_at                          TIMESTAMPTZ(3)  NOT NULL,
    updated_at                          TIMESTAMPTZ(3)  NOT NULL,
    durable_task_id                     UUID,
    decision_snapshot                   JSONB,
    durable_task_generation             BIGINT CHECK (durable_task_generation > 0),
    durable_task_stop_generation        BIGINT CHECK (durable_task_stop_generation >= 0),
    durable_task_started_at             TIMESTAMPTZ(3),
    durable_task_runtime_accounted_at   TIMESTAMPTZ(3),
    durable_task_execution_deadline_at  TIMESTAMPTZ(3)
) WITH (fillfactor = 80);

CREATE INDEX idx_runs_turn_id_fencing_token
    ON loops.runs (turn_id, fencing_token);

CREATE INDEX idx_runs_thread_id_status_fencing_token
    ON loops.runs (thread_id, status, fencing_token DESC);

CREATE INDEX idx_runs_fleet_id_status_fencing_token
    ON loops.runs (fleet_id, status, fencing_token DESC);

CREATE INDEX idx_runs_runner_id_created_at_id
    ON loops.runs (runner_id, created_at DESC, id DESC);

-- Serves workspace-filtered operator run pages (`afd_fleet_ops/src/sql/select_runner_run_page.sql`).
CREATE INDEX idx_runs_runner_id_workspace_id_created_at_id
    ON loops.runs (runner_id, workspace_id, created_at DESC, id DESC);

CREATE INDEX idx_runs_runner_id_status
    ON loops.runs (runner_id, status);

CREATE INDEX idx_runs_runner_id_unbilled
    ON loops.runs (runner_id)
    WHERE billed_at IS NULL;

CREATE INDEX idx_runs_runner_id_settled_at_id
    ON loops.runs (runner_id, settled_at DESC, id DESC)
    WHERE settled_at IS NOT NULL;

CREATE INDEX idx_runs_active_connection_id
    ON loops.runs (active_connection_id)
    WHERE active_connection_id IS NOT NULL AND settled_at IS NULL;

CREATE INDEX idx_runs_unsettled_expires
    ON loops.runs (status, run_expires_at, id)
    WHERE settled_at IS NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON loops.runs TO api_runtime;

ALTER TABLE loops.threads ADD CONSTRAINT fk_threads_active_run_id
    FOREIGN KEY (active_run_id) REFERENCES loops.runs (id)
    ON DELETE SET NULL DEFERRABLE INITIALLY DEFERRED;
