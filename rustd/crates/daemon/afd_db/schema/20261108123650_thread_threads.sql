-- One fenced execution queue: who may run it, the next fencing token, the sticky runner,
-- and (for a fleet's chat row, where `id = fleet_id`) the sandbox park. Kept off the fleet's
-- row so assignment does not lock the row every edit compares against. A fleet's chat row
-- has `id = fleet_id`; each durable task that has run holds its own row with `id` equal to
-- the task's id and `fleet_id` equal to its fleet. Design and foreign-key reasons:
-- docs/architecture/thread_model.md.
CREATE TABLE thread.threads (
    id                          UUID PRIMARY KEY,
    fleet_id                    UUID NOT NULL REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    last_runner_id              UUID REFERENCES runner.runners(id) ON DELETE SET NULL,
    fencing_token               BIGINT NOT NULL,
    run_expires_at            TIMESTAMPTZ(3) NOT NULL,
    park_expires_at             TIMESTAMPTZ(3),
    created_at                  TIMESTAMPTZ(3) NOT NULL,
    updated_at                  TIMESTAMPTZ(3) NOT NULL
) WITH (fillfactor = 70);

-- Serves the fleet's ON DELETE CASCADE. The column never changes after insert, so the index
-- does not block the heap-only update every renewal makes.
CREATE INDEX idx_threads_fleet_id ON thread.threads (fleet_id);

CREATE INDEX idx_threads_last_runner_id_parked
    ON thread.threads (last_runner_id) WHERE park_expires_at IS NOT NULL;

-- The runner alone: every renewal moves `run_expires_at`, and an index on it would
-- block heap-only updates. Serves the foreign key's SET NULL when a runner goes.
CREATE INDEX idx_threads_last_runner_id ON thread.threads (last_runner_id);

GRANT SELECT, INSERT, UPDATE ON thread.threads TO api_runtime;
