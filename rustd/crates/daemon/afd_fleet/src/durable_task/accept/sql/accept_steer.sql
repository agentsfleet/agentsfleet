-- Single-statement steer acceptance: cancels any active wait,
-- advances the task's input sequence (and generation/status when waking), retires superseded
-- continuations from `loops.active_turns` into `loops.done_turns`, and inserts both the immutable binding
-- item and its shared-key input row.
--
-- $1 durable_task_id · $2 fleet_id · $3 workspace_id · $4 item_id · $5 turn_id ·
-- $6 binding_key · $7 ordinal · $8 binding_digest · $9 action · $10 wake (bool) ·
-- $11 ready status · $12 continuation producer · $13 accepted_text · $14 interpretation · $15 cancelled status
WITH instant AS MATERIALIZED (
    SELECT clock_timestamp() AS at
), updated_task AS (
    UPDATE fleet.tasks
    SET input_sequence = input_sequence + 1,
        generation = generation + $10::boolean::integer,
        stop_generation = stop_generation + $10::boolean::integer,
        status = CASE WHEN $10 THEN $11 ELSE status END,
        wait_cancelled_at = CASE
            WHEN $10 AND wait_head IS NOT NULL AND wait_cancelled_at IS NULL
                THEN (SELECT at FROM instant)
            ELSE wait_cancelled_at
        END,
        wait_state = CASE
            WHEN $10 AND wait_head IS NOT NULL AND wait_cancelled_at IS NULL
                THEN jsonb_set(wait_state, '{updated_at}', to_jsonb((SELECT at FROM instant)))
            ELSE wait_state
        END,
        resource_version = resource_version + 1,
        updated_at = (SELECT at FROM instant)
    WHERE id = $1
    RETURNING id, fleet_id, workspace_id, input_sequence, generation, resource_version
), retired_inbox AS (
    DELETE FROM loops.active_turns a
    USING updated_task t
    WHERE $10
      AND a.durable_task_id = t.id AND a.fleet_id = t.fleet_id
      AND a.workspace_id = t.workspace_id
      AND a.producer = ANY($12::text[])
      AND a.durable_task_generation IS DISTINCT FROM t.generation
      AND NOT EXISTS (
          SELECT 1 FROM loops.runs l
          WHERE l.fleet_id = a.fleet_id AND l.turn_id = a.id
      )
    RETURNING a.*
), archived_continuations AS (
    INSERT INTO loops.done_turns (
        id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status,
        producer, producer_key, payload_digest, request_json,
        reply_provider, reply_address, resumes_turn_id, root_turn_id, run_fence,
        input_run_id, input_fence, opened_at, interpreted_at, settled_at,
        durable_task_id, durable_task_generation,
        durable_task_activity, durable_task_activity_sequence,
        opening_counted, created_at
    )
    SELECT r.id, r.sequence, r.thread_id, r.fleet_id, r.workspace_id, r.kind, r.actor, $15,
           r.producer, r.producer_key, r.payload_digest, r.request_json,
           r.reply_provider, r.reply_address, r.resumes_turn_id, r.root_turn_id, r.run_fence,
           r.input_run_id, r.input_fence, r.opened_at, r.interpreted_at,
           (SELECT at FROM instant),
           r.durable_task_id, r.durable_task_generation,
           r.durable_task_activity, r.durable_task_activity_sequence,
           (r.opened_at IS NOT NULL), r.created_at
    FROM retired_inbox r
), refreshed_lanes AS (
    UPDATE loops.threads l
    SET ready_at = (
        SELECT MIN(i.created_at)
        FROM loops.active_turns i
        WHERE i.thread_id = l.id
          AND i.id NOT IN (SELECT id FROM retired_inbox)
    ),
    updated_at = (SELECT at FROM instant)
    WHERE l.id IN (SELECT DISTINCT thread_id FROM retired_inbox)
      AND l.active_run_id IS NULL
      AND l.active_connection_id IS NULL
      AND l.run_expires_at <= (SELECT at FROM instant)
), inserted_item AS (
    INSERT INTO fleet.task_items
        (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action,
         durable_task_id, created_at, updated_at)
    SELECT $4, $2, $3, $5, $6, $7, $8, $9, $1, instant.at, instant.at
    FROM instant
    RETURNING id
), inserted_input AS (
    INSERT INTO fleet.task_inputs
        (id, durable_task_id, fleet_id, workspace_id, sequence,
         instruction, parsed_intent, created_at, updated_at)
    SELECT inserted_item.id, updated_task.id, updated_task.fleet_id, updated_task.workspace_id,
           updated_task.input_sequence, $13, $14, instant.at, instant.at
    FROM inserted_item
    CROSS JOIN updated_task
    CROSS JOIN instant
)
SELECT input_sequence, generation, resource_version FROM updated_task
