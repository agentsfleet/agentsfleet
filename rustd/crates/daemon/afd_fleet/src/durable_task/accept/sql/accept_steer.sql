-- Single-statement steer acceptance (M265_002 S9(a) + F15): cancels any active wait,
-- advances the task's input sequence (and generation/status when waking), retires superseded
-- continuations, and inserts both the immutable binding item and its shared-key input row.
--
-- $1 durable_task_id · $2 fleet_id · $3 workspace_id · $4 item_id · $5 turn_id ·
-- $6 binding_key · $7 ordinal · $8 binding_digest · $9 action · $10 wake (bool) ·
-- $11 ready status · $12 continuation producer · $13 accepted_text · $14 interpretation
WITH instant AS MATERIALIZED (
    SELECT clock_timestamp() AS at
), updated_task AS (
    UPDATE fleet.durable_tasks
    SET input_sequence = input_sequence + 1,
        generation = generation + $10::boolean::integer,
        stop_generation = stop_generation + $10::boolean::integer,
        status = CASE WHEN $10 THEN $11 ELSE status END,
        wait_cancelled_at = CASE
            WHEN $10 AND wait_sequence IS NOT NULL AND wait_cancelled_at IS NULL
                THEN (SELECT at FROM instant)
            ELSE wait_cancelled_at
        END,
        wait_updated_at = CASE
            WHEN $10 AND wait_sequence IS NOT NULL AND wait_cancelled_at IS NULL
                THEN (SELECT at FROM instant)
            ELSE wait_updated_at
        END,
        resource_version = resource_version + 1,
        updated_at = (SELECT at FROM instant)
    WHERE id = $1
    RETURNING id, fleet_id, workspace_id, input_sequence, generation
), retired_continuations AS (
    UPDATE thread.turns a
    SET settled_at = (SELECT at FROM instant), updated_at = (SELECT at FROM instant)
    FROM updated_task t
    WHERE $10
      AND a.durable_task_id = t.id AND a.thread_id = t.fleet_id
      AND a.workspace_id = t.workspace_id AND a.settled_at IS NULL
      AND a.producer = $12
      AND a.durable_task_generation IS DISTINCT FROM t.generation
      AND NOT EXISTS (
          SELECT 1 FROM thread.runs l
          WHERE l.fleet_id = a.thread_id AND l.turn_id = a.id
      )
), inserted_item AS (
    INSERT INTO fleet.durable_task_items
        (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action,
         durable_task_id, created_at, updated_at)
    SELECT $4, $2, $3, $5, $6, $7, $8, $9, $1, instant.at, instant.at
    FROM instant
    RETURNING id
), inserted_input AS (
    INSERT INTO fleet.durable_task_inputs
        (id, durable_task_id, fleet_id, workspace_id, sequence,
         accepted_text, interpretation, created_at, updated_at)
    SELECT inserted_item.id, updated_task.id, updated_task.fleet_id, updated_task.workspace_id,
           updated_task.input_sequence, $13, $14, instant.at, instant.at
    FROM inserted_item
    CROSS JOIN updated_task
    CROSS JOIN instant
)
SELECT input_sequence, generation FROM updated_task
