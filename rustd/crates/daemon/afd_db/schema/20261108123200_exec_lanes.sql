-- Unified fenced execution lanes for chat threads, durable tasks, and async subagents.
-- Chat lanes carry `id = fleet_id`; durable task lanes carry `id = durable_task_id`;
-- child subagent lanes carry a minted UUIDv7 and non-null `parent_lane_id`.
-- `required_tags` stays solely on `fleet.fleets` (SQL-ONEFACT), joined at schedule claim.
-- Warm sandbox affinity lives separately in `runner.parks`.
-- `ready_at` is the STS-clean NULL marker indexed by `idx_lanes_ready_schedule`:
-- non-NULL when idle with waiting `exec.inbox` work, NULL while idle-empty or active.
CREATE TABLE exec.lanes (
    id                  UUID PRIMARY KEY,
    workspace_id        UUID NOT NULL,
    fleet_id            UUID NOT NULL,
    tenant_id           UUID NOT NULL,
    parent_lane_id      UUID REFERENCES exec.lanes (id) ON DELETE CASCADE,
    lane_type           TEXT NOT NULL,
    role_name           TEXT,
    model_override      TEXT,
    workspace_mode      TEXT,
    status              TEXT NOT NULL,
    fencing_token       BIGINT NOT NULL,
    active_attempt_id   UUID,
    last_runner_id      UUID REFERENCES runner.runners (id) ON DELETE SET NULL,
    active_conn_id      UUID REFERENCES runner.connections (id) ON DELETE SET NULL,
    run_expires_at      TIMESTAMPTZ(3) NOT NULL,
    head_checkpoint_id  UUID,
    next_ckpt_gen       BIGINT CHECK (next_ckpt_gen > 0),
    ready_at            TIMESTAMPTZ(3),
    created_at          TIMESTAMPTZ(3) NOT NULL,
    updated_at          TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT fk_lanes_fleet_scope FOREIGN KEY (fleet_id, workspace_id, tenant_id)
        REFERENCES fleet.fleets (id, workspace_id, tenant_id) ON DELETE CASCADE
) WITH (fillfactor = 70);

-- Serves `FOR UPDATE SKIP LOCKED` disjoint lane claims across replicas.
CREATE INDEX idx_lanes_ready_schedule
    ON exec.lanes (ready_at ASC, id ASC)
    WHERE ready_at IS NOT NULL;

-- Serves fleet cascade deletes and per-fleet lane lookups.
CREATE INDEX idx_lanes_fleet_id ON exec.lanes (fleet_id);

-- Serves parent-lane cascade deletes and subagent trees.
CREATE INDEX idx_lanes_parent_lane_id
    ON exec.lanes (parent_lane_id)
    WHERE parent_lane_id IS NOT NULL;

-- Serves bulk reap when a host connection expires or is superseded.
CREATE INDEX idx_lanes_active_conn_id
    ON exec.lanes (active_conn_id)
    WHERE active_conn_id IS NOT NULL;

-- Serves foreign key SET NULL when a runner is deleted.
CREATE INDEX idx_lanes_last_runner_id ON exec.lanes (last_runner_id);

GRANT SELECT, INSERT, UPDATE, DELETE ON exec.lanes TO api_runtime;
