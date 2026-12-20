-- `resource_version` is positive for optimistic concurrency (`ETag` / `If-Match`).
-- Active clock state (`fire_at`, `fired_count`) lives solely in `loops.timers`
-- (`SQL-ONEFACT`); deleting a schedule or fleet cascades its timer rows.
CREATE TABLE fleet.schedules (
    id               UUID PRIMARY KEY,
    fleet_id         UUID    NOT NULL REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    source           TEXT    NOT NULL,
    cron_expression  TEXT    NOT NULL,
    timezone         TEXT    NOT NULL,
    message          TEXT    NOT NULL,
    once             BOOLEAN NOT NULL,
    exact_timing     BOOLEAN NOT NULL,
    max_iterations   INTEGER,
    daemon           BOOLEAN NOT NULL,
    desired_status   TEXT    NOT NULL,
    resource_version BIGINT  NOT NULL,
    created_at       TIMESTAMPTZ(3) NOT NULL,
    updated_at       TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT ck_schedules_resource_version_positive CHECK (resource_version > 0),
    CONSTRAINT ck_schedules_max_iterations_positive CHECK (max_iterations IS NULL OR max_iterations > 0)
);

CREATE INDEX idx_schedules_fleet_id_created_at ON fleet.schedules (fleet_id, created_at);

GRANT SELECT, INSERT, UPDATE, DELETE ON fleet.schedules TO api_runtime;
