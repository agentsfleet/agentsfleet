-- One fenced execution queue: who may run it, the next fencing token, the active host
-- connection, and the sticky runner. Warm sandbox parks live separately in `runner.parks`.
-- Kept off the fleet's row so assignment does not lock the row every edit compares against.
-- A fleet's chat row has `id = fleet_id`; each durable task that has run holds its own row
-- with `id` equal to the task's id and `fleet_id` equal to its fleet.
CREATE TABLE thread.threads (
    id                          UUID PRIMARY KEY,
    fleet_id                    UUID NOT NULL REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    last_runner_id              UUID REFERENCES runner.runners(id) ON DELETE SET NULL,
    active_conn_id              UUID REFERENCES runner.connections(id) ON DELETE SET NULL,
    fencing_token               BIGINT NOT NULL,
    run_expires_at              TIMESTAMPTZ(3) NOT NULL,
    created_at                  TIMESTAMPTZ(3) NOT NULL,
    updated_at                  TIMESTAMPTZ(3) NOT NULL
) WITH (fillfactor = 70);

-- Serves the fleet's ON DELETE CASCADE.
CREATE INDEX idx_threads_fleet_id ON thread.threads (fleet_id);

-- Serves bulk reap when a host connection expires or is superseded.
CREATE INDEX idx_threads_active_conn_id
    ON thread.threads (active_conn_id)
    WHERE active_conn_id IS NOT NULL;

-- Serves the foreign key's SET NULL when a runner goes.
CREATE INDEX idx_threads_last_runner_id ON thread.threads (last_runner_id);

GRANT SELECT, INSERT, UPDATE ON thread.threads TO api_runtime;
