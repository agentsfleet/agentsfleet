-- Reusable custom subagent role definitions created via `define_subagent` and
-- scoped to a conversation's root `loops.threads` row. Stored in its own table
-- rather than on `loops.threads` because one role definition outlives individual
-- child invocations and is resolved by `(root_thread_id, name)` on every
-- `invoke_subagent` call (`afd_fleet::subagent::{define, spawn}`).
-- Fleet and workspace deletions cascade through `root_thread_id -> loops.threads(id)`.
CREATE TABLE loops.subagent_roles (
    id              UUID PRIMARY KEY,
    root_thread_id  UUID NOT NULL REFERENCES loops.threads (id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    description     TEXT NOT NULL,
    system_prompt   TEXT NOT NULL,
    write_tools     BOOLEAN NOT NULL,
    mcp_tools       BOOLEAN NOT NULL,
    subagent_tools  BOOLEAN NOT NULL,
    created_at      TIMESTAMPTZ(3) NOT NULL,
    updated_at      TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_subagent_roles_root_name UNIQUE (root_thread_id, name)
) WITH (fillfactor = 80);

GRANT SELECT, INSERT, UPDATE, DELETE ON loops.subagent_roles TO api_runtime;
