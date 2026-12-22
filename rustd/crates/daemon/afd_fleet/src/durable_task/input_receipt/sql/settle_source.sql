WITH instant AS MATERIALIZED (
    SELECT clock_timestamp() AS at
), removed AS (
    DELETE FROM loops.active_turns
    WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3 AND interpreted_at IS NOT NULL
    RETURNING *
), archived AS (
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
    FROM removed r
    RETURNING id
)
UPDATE loops.threads l
SET ready_at = (
    SELECT MIN(i.created_at)
    FROM loops.active_turns i
    WHERE i.thread_id = l.id
      AND i.id NOT IN (SELECT id FROM removed)
),
updated_at = (SELECT at FROM instant)
WHERE l.id IN (SELECT DISTINCT thread_id FROM removed)
  AND l.active_run_id IS NULL
  AND l.active_connection_id IS NULL
  AND l.run_expires_at <= (SELECT at FROM instant)
