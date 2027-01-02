-- Verification history for a task. The mutable task only knows the latest
-- generation. A paid call can settle at most once, so its UUIDv7 is this row's
-- id. The parent call identifies the reporting runner and its policy.
-- Read by the durable-task outcome audit (docs/architecture/durable_task_readiness.md).
-- A checkpoint id is an observation, never a pin. File retention can expire it.
-- Deleting the task erases this history without touching financial accounting.
CREATE TABLE fleet.task_assessments (
    id UUID PRIMARY KEY REFERENCES runner.decision_calls(id),
    durable_task_id UUID NOT NULL,
    fleet_id UUID NOT NULL,
    workspace_id UUID NOT NULL,
    generation BIGINT NOT NULL CHECK (generation > 0),
    stop_generation BIGINT NOT NULL CHECK (stop_generation >= 0),
    goal_hash TEXT NOT NULL,
    covered_input_sequence BIGINT NOT NULL CHECK (covered_input_sequence >= 0),
    confirmed_commit_sequence BIGINT NOT NULL CHECK (confirmed_commit_sequence >= 0),
    checkpoint_id UUID,
    status TEXT NOT NULL,
    reason TEXT,
    created_at TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_task_assessments_generation UNIQUE (durable_task_id, generation),
    CONSTRAINT fk_task_assessments_task FOREIGN KEY (durable_task_id, fleet_id, workspace_id)
        REFERENCES fleet.tasks(id, fleet_id, workspace_id) ON DELETE CASCADE
);

CREATE FUNCTION fleet.task_assessments_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'task_assessments is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_task_assessments_refuse_update BEFORE UPDATE ON fleet.task_assessments
    FOR EACH ROW EXECUTE FUNCTION fleet.task_assessments_refuse_update();

GRANT SELECT, INSERT ON fleet.task_assessments TO api_runtime;
