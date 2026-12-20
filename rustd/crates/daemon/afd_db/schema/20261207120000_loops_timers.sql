-- Durable timers and native recurring crons dispatched across daemon replicas
-- through `FOR UPDATE SKIP LOCKED`. Enum columns (`timer_type`, `cancel_condition`)
-- carry no SQL `CHECK (col IN (...))` or string `DEFAULT` literals (`STS`):
-- Rust types and `garde` validate every spelling at the boundary.
CREATE TABLE loops.timers (
    id                  UUID PRIMARY KEY,
    workspace_id        UUID REFERENCES identity.workspaces(id) ON DELETE CASCADE,
    fleet_id            UUID REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    thread_id           UUID REFERENCES loops.threads(id) ON DELETE CASCADE,
    schedule_id         UUID REFERENCES fleet.schedules(id) ON DELETE CASCADE,
    durable_task_id     UUID REFERENCES fleet.tasks(id) ON DELETE CASCADE,
    timer_type          TEXT NOT NULL,
    prompt              TEXT NOT NULL,
    fire_at             TIMESTAMPTZ(3) NOT NULL,
    cancel_condition    TEXT NOT NULL,
    cancel_sender_id    UUID,
    cron_expression     TEXT,
    timezone            TEXT,
    exact_timing        BOOLEAN NOT NULL,
    max_iterations      INTEGER,
    fired_count         INTEGER NOT NULL,
    daemon              BOOLEAN NOT NULL,
    -- No FK: timers outlive pruned or reaped runs, like `loops.active_turns.input_run_id`.
    created_by_run_id   UUID,
    cancelled_at        TIMESTAMPTZ(3),
    fired_at            TIMESTAMPTZ(3),
    created_at          TIMESTAMPTZ(3) NOT NULL,
    updated_at          TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT ck_timers_max_iterations_positive
        CHECK (max_iterations IS NULL OR max_iterations > 0),
    CONSTRAINT ck_timers_fired_count_nonnegative
        CHECK (fired_count >= 0)
) WITH (fillfactor = 70);

-- Dispatcher claim and adaptive `MIN(fire_at)` sleep probe.
CREATE INDEX idx_timers_due
    ON loops.timers (fire_at, id)
    WHERE cancelled_at IS NULL AND fired_at IS NULL;

-- Serves `identity.workspaces` cascade deletes.
CREATE INDEX idx_timers_workspace_id
    ON loops.timers (workspace_id)
    WHERE workspace_id IS NOT NULL;

-- Turn-intake early-cancel CTE lookup by thread, condition, and sender.
CREATE INDEX idx_timers_thread_active
    ON loops.timers (thread_id, cancel_condition, cancel_sender_id)
    WHERE cancelled_at IS NULL AND fired_at IS NULL AND thread_id IS NOT NULL;

-- Serves `fleet.schedules` cascade and schedule mutation lookups.
CREATE INDEX idx_timers_schedule_id
    ON loops.timers (schedule_id)
    WHERE schedule_id IS NOT NULL;

-- Serves active per-schedule next-fire reads (`afd_cron/src/sql/list_for_fleet.sql`).
CREATE INDEX idx_timers_schedule_active_fire
    ON loops.timers (schedule_id, fire_at)
    WHERE cancelled_at IS NULL AND fired_at IS NULL AND schedule_id IS NOT NULL;

-- Serves fleet listing and `fleet.fleets` cascade deletes.
CREATE INDEX idx_timers_fleet_id
    ON loops.timers (fleet_id)
    WHERE fleet_id IS NOT NULL;

-- Serves active per-fleet ordered timer listing (`afd_cron/src/timer/sql/list_fleet_timers.sql`).
CREATE INDEX idx_timers_fleet_active_fire
    ON loops.timers (fleet_id, fire_at, id)
    WHERE cancelled_at IS NULL AND fired_at IS NULL AND fleet_id IS NOT NULL;

-- Serves task-scoped (`daemon = false`) cancellation and `fleet.tasks` cascade.
CREATE INDEX idx_timers_durable_task_id
    ON loops.timers (durable_task_id)
    WHERE durable_task_id IS NOT NULL;

-- Deduplicates cluster-wide system timers (`workspace_id IS NULL`) per `timer_type`.
CREATE UNIQUE INDEX uq_timers_cluster_system_active
    ON loops.timers (timer_type)
    WHERE workspace_id IS NULL AND cancelled_at IS NULL AND fired_at IS NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON loops.timers TO api_runtime;
