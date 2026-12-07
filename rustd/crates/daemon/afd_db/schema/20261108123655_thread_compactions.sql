-- Private working state for one conversation, one row per thread: a fleet's chat. Only a
-- compaction writes it: each run of the thread receives it inline on assignment and saves the
-- summary its compaction writes, fenced by the run. `resource_version` mirrors the document's
-- generation and is written with it in the same statement. It goes with its thread, which goes
-- with its fleet.
CREATE TABLE thread.compactions (
    thread_id           UUID PRIMARY KEY REFERENCES thread.threads(id) ON DELETE CASCADE,
    resource_version    BIGINT NOT NULL,
    document            JSONB NOT NULL,
    created_at          TIMESTAMPTZ(3) NOT NULL,
    updated_at          TIMESTAMPTZ(3) NOT NULL
);

GRANT SELECT, INSERT, UPDATE, DELETE ON thread.compactions TO api_runtime;
