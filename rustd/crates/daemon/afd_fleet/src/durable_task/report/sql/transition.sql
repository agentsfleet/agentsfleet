-- Cancels any active wait, advances task state and generations, and retires superseded
-- never-issued continuations from `loops.active_turns` into `loops.done_turns` in one statement.
WITH instant AS MATERIALIZED (
    SELECT clock_timestamp() AS at
), moved AS (
    UPDATE fleet.tasks
    SET status = $2,
        generation = generation + 1,
        stop_generation = stop_generation + 1,
        resource_version = resource_version + 1,
        terminal_at = CASE WHEN $3 THEN (SELECT at FROM instant) ELSE terminal_at END,
        checkpoint_cleanup_at = (SELECT at FROM instant),
        wait_cancelled_at = CASE
            WHEN wait_head IS NOT NULL AND wait_cancelled_at IS NULL THEN (SELECT at FROM instant)
            ELSE wait_cancelled_at
        END,
        wait_state = CASE
            WHEN wait_head IS NOT NULL AND wait_cancelled_at IS NULL
                THEN jsonb_set(wait_state, '{updated_at}', to_jsonb(now()))
            ELSE wait_state
        END,
        updated_at = now()
    WHERE id = $1
    RETURNING id, fleet_id, workspace_id, generation
), advanced_messages AS (
    -- While running, a task can receive child replies and notes to itself.
    -- Carry pending messages forward only on an ordinary ready transition.
    UPDATE loops.active_turns a
    SET durable_task_generation = t.generation, updated_at = now()
    FROM moved t
    WHERE $6::boolean
      AND a.thread_id = t.id AND a.durable_task_id = t.id
      AND a.workspace_id = t.workspace_id AND a.fleet_id = t.fleet_id
      AND a.producer = $5 AND a.durable_task_generation = t.generation - 1
      AND NOT EXISTS (
          SELECT 1 FROM loops.runs l
          WHERE l.fleet_id = a.fleet_id AND l.turn_id = a.id
      )
), retired_inbox AS (
    DELETE FROM loops.active_turns a
    USING moved t
    WHERE a.durable_task_id = t.id
      AND a.fleet_id = t.fleet_id
      AND a.workspace_id = t.workspace_id
      AND (a.producer = ANY($4::text[])
           OR (a.producer = $5 AND NOT $6::boolean))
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
    SELECT r.id, r.sequence, r.thread_id, r.fleet_id, r.workspace_id, r.kind, r.actor, r.status,
           r.producer, r.producer_key, r.payload_digest, r.request_json,
           r.reply_provider, r.reply_address, r.resumes_turn_id, r.root_turn_id, r.run_fence,
           r.input_run_id, r.input_fence, r.opened_at, r.interpreted_at,
           (SELECT at FROM instant),
           r.durable_task_id, r.durable_task_generation,
           r.durable_task_activity, r.durable_task_activity_sequence,
           (r.opened_at IS NOT NULL), r.created_at
    FROM retired_inbox r
)
UPDATE loops.threads l
SET ready_at = (
    SELECT MIN(i.created_at)
    FROM loops.active_turns i
    WHERE i.thread_id = l.id
      AND i.id NOT IN (SELECT id FROM retired_inbox)
),
updated_at = now()
WHERE l.id IN (SELECT DISTINCT thread_id FROM retired_inbox)
  AND l.active_run_id IS NULL
  AND l.active_connection_id IS NULL
  AND l.run_expires_at <= (SELECT at FROM instant)
