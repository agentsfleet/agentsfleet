-- Accepted input meaning, kept apart from pending queue delivery. `id` is the item's own primary
-- key (`F15`), and `sequence` is per-task order, allocated under the task row's lock. The meaning
-- is written once, so its UPDATE is refused. An input also keeps its one apply receipt, NULL
-- together until the run that applied it writes it and then written once: the retry key and request
-- digest. Read by `afd_fleet/src/durable_task/input_receipt/sql/replay.sql`.
CREATE TABLE fleet.task_inputs (
    id                  UUID PRIMARY KEY,
    durable_task_id     UUID NOT NULL,
    fleet_id            UUID NOT NULL,
    workspace_id        UUID NOT NULL,
    sequence            BIGINT NOT NULL CHECK (sequence > 0),
    instruction         TEXT NOT NULL,
    parsed_intent       TEXT NOT NULL,
    operation_id        UUID,
    payload_hash        TEXT,
    created_at          TIMESTAMPTZ(3) NOT NULL,
    updated_at          TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT fk_task_inputs_task_scope FOREIGN KEY (durable_task_id, fleet_id, workspace_id)
        REFERENCES fleet.tasks (id, fleet_id, workspace_id) ON DELETE CASCADE,
    CONSTRAINT fk_task_inputs_item_scope FOREIGN KEY (id, fleet_id, workspace_id)
        REFERENCES fleet.task_items (id, fleet_id, workspace_id) ON DELETE CASCADE
        DEFERRABLE INITIALLY DEFERRED,
    CONSTRAINT uq_task_inputs_task_sequence UNIQUE (durable_task_id, sequence),
    CONSTRAINT ck_task_inputs_receipt_all_or_none CHECK (
        num_nulls(operation_id, payload_hash) IN (0, 2))
);

-- One operation answers one receipt per fleet; an item's reply receipt is checked beside it.
CREATE UNIQUE INDEX uq_task_inputs_fleet_operation ON fleet.task_inputs (fleet_id, operation_id)
    WHERE operation_id IS NOT NULL;

CREATE FUNCTION fleet.task_inputs_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'task_inputs is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_task_inputs_refuse_update
    BEFORE UPDATE OF id, durable_task_id, fleet_id, workspace_id, sequence,
        instruction, parsed_intent, created_at ON fleet.task_inputs
    FOR EACH ROW EXECUTE FUNCTION fleet.task_inputs_refuse_update();

CREATE TRIGGER trg_task_inputs_refuse_receipt
    BEFORE UPDATE OF operation_id, payload_hash ON fleet.task_inputs
    FOR EACH ROW WHEN (OLD.payload_hash IS NOT NULL)
    EXECUTE FUNCTION fleet.task_inputs_refuse_update();

GRANT SELECT, INSERT, DELETE ON fleet.task_inputs TO api_runtime;
GRANT UPDATE (operation_id, payload_hash, updated_at)
    ON fleet.task_inputs TO api_runtime;
