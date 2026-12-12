-- Publication authority, recorded before any branch mutation, and its acknowledgement. The
-- request columns are written once; only `status`, `commit_oid` and the private `target` change.
-- Ids are opaque, with no foreign key, so the effect and its receipt survive task and fleet
-- purge; a task's purge clears only its private `target`.
CREATE TABLE fleet.task_commits (
    id UUID PRIMARY KEY,
    durable_task_id UUID NOT NULL,
    fleet_id UUID NOT NULL,
    workspace_id UUID NOT NULL,
    source_item_id UUID NOT NULL,
    original_run_id UUID NOT NULL,
    original_runner_id UUID NOT NULL,
    original_fence BIGINT NOT NULL,
    durable_task_generation BIGINT NOT NULL CHECK (durable_task_generation > 0),
    stop_generation BIGINT NOT NULL CHECK (stop_generation >= 0),
    ordinal BIGINT NOT NULL CHECK (ordinal > 0),
    operation_id UUID NOT NULL,
    covered_input_sequence BIGINT NOT NULL CHECK (covered_input_sequence >= 0),
    expected_head TEXT NOT NULL,
    tested_tree TEXT NOT NULL,
    request_digest TEXT NOT NULL,
    github_repository_id BIGINT NOT NULL,
    github_installation_id BIGINT NOT NULL,
    issuance_expires_at TIMESTAMPTZ(3) NOT NULL,
    -- The acknowledgement (`prepared` through `confirmed`, `unknown` or `refused`) and the
    -- confirmed remote commit, read by `afd_fleet/src/durable_task/effects/sql/`.
    status TEXT NOT NULL,
    commit_oid TEXT,
    -- Private repository, branch and workflow details; NULL once the task is purged.
    target JSONB,
    created_at TIMESTAMPTZ(3) NOT NULL,
    updated_at TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_task_commits_ordinal UNIQUE (durable_task_id, ordinal),
    CONSTRAINT uq_task_commits_operation UNIQUE (durable_task_id, operation_id)
);

-- The request never changes, and a target is only ever cleared.
CREATE FUNCTION fleet.task_commits_refuse_update() RETURNS trigger AS $$
BEGIN RAISE EXCEPTION 'task_commits request is append-only'; END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_task_commits_refuse_update BEFORE UPDATE OF id, durable_task_id,
    fleet_id, workspace_id, source_item_id, original_run_id, original_runner_id, original_fence,
    durable_task_generation, stop_generation, ordinal, operation_id, covered_input_sequence,
    expected_head, tested_tree, request_digest, github_repository_id, github_installation_id,
    issuance_expires_at, created_at ON fleet.task_commits
    FOR EACH ROW EXECUTE FUNCTION fleet.task_commits_refuse_update();

CREATE TRIGGER trg_task_commits_refuse_target BEFORE UPDATE OF target
    ON fleet.task_commits
    FOR EACH ROW WHEN (NEW.target IS NOT NULL)
    EXECUTE FUNCTION fleet.task_commits_refuse_update();

-- A task's purge clears its commits' private target in the same statement; the opaque commit
-- and its acknowledgement stay. SECURITY DEFINER, as the payload's cascade ran as the owner, so
-- the purge never depends on the deleting role's grants.
CREATE FUNCTION fleet.task_commits_purge_target() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path TO pg_catalog, fleet
AS $$
BEGIN
    UPDATE fleet.task_commits SET target = NULL, updated_at = now()
     WHERE durable_task_id = OLD.id AND fleet_id = OLD.fleet_id
       AND workspace_id = OLD.workspace_id AND target IS NOT NULL;
    RETURN NULL;
END;
$$;

CREATE TRIGGER trg_tasks_purge_commit_target AFTER DELETE ON fleet.tasks
    FOR EACH ROW EXECUTE FUNCTION fleet.task_commits_purge_target();

GRANT SELECT, INSERT ON fleet.task_commits TO api_runtime;
GRANT UPDATE (status, commit_oid, target, updated_at) ON fleet.task_commits TO api_runtime;
