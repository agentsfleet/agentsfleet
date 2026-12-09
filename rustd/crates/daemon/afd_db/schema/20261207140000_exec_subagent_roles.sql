-- Reusable custom subagent role definitions created via `define_subagent` and
-- scoped to a conversation's root `exec.lanes` row. Stored in its own table
-- rather than on `exec.lanes` because one role definition outlives individual
-- child invocations and is resolved by `(root_lane_id, name)` on every
-- `invoke_subagent` call (`afd_fleet::subagent::{define, spawn}`).
-- Readers:
-- - `id`, `workspace_id`, `fleet_id`, `root_lane_id`, `name`, `description`,
--   `system_prompt`, `write_tools`, `mcp_tools`, `subagent_tools`,
--   `created_at`, `updated_at`: read by `afd_fleet::subagent::spawn` when
--   resolving a custom `type_name` and enforcing parent privilege intersection.
CREATE TABLE exec.subagent_roles (
    id              UUID PRIMARY KEY,
    workspace_id    UUID NOT NULL,
    fleet_id        UUID NOT NULL,
    root_lane_id    UUID NOT NULL REFERENCES exec.lanes (id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    description     TEXT NOT NULL,
    system_prompt   TEXT NOT NULL,
    write_tools     BOOLEAN NOT NULL,
    mcp_tools       BOOLEAN NOT NULL,
    subagent_tools  BOOLEAN NOT NULL,
    created_at      TIMESTAMPTZ(3) NOT NULL,
    updated_at      TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_subagent_roles_root_name UNIQUE (root_lane_id, name),
    CONSTRAINT fk_subagent_roles_fleet_scope FOREIGN KEY (fleet_id, workspace_id)
        REFERENCES fleet.fleets (id, workspace_id) ON DELETE CASCADE
) WITH (fillfactor = 80);

-- Serves fleet cascade deletes and per-fleet role lookups.
CREATE INDEX idx_subagent_roles_fleet_id ON exec.subagent_roles (fleet_id);

-- Serves workspace-scoped audit and cascade deletes.
CREATE INDEX idx_subagent_roles_workspace_id ON exec.subagent_roles (workspace_id);

GRANT SELECT, INSERT, UPDATE, DELETE ON exec.subagent_roles TO api_runtime;
