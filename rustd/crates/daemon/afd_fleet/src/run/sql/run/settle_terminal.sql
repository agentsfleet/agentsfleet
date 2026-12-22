-- Archives a terminal inbox row into `loops.done_turns` and recomputes `loops.threads.ready_at`.
-- `$4` is the status an open event holds (RECEIVED).
WITH removed AS (
  DELETE FROM loops.active_turns a
  WHERE a.fleet_id = $1 AND a.id = $2 AND a.run_fence = $3
    AND a.opened_at IS NOT NULL AND a.status <> $4
  RETURNING a.*
), archived AS (
  INSERT INTO loops.done_turns
    (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status,
     producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
     resumes_turn_id, root_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
     settled_at, durable_task_id, durable_task_generation, durable_task_activity,
     durable_task_activity_sequence, opening_counted, created_at)
  SELECT r.id, r.sequence, r.thread_id, r.fleet_id, r.workspace_id, r.kind, r.actor, r.status,
         r.producer, r.producer_key, r.payload_digest, r.request_json, r.reply_provider, r.reply_address,
         r.resumes_turn_id, r.root_turn_id, r.run_fence, r.input_run_id, r.input_fence,
         r.opened_at, r.interpreted_at, clock_timestamp(),
         r.durable_task_id, r.durable_task_generation, r.durable_task_activity,
         r.durable_task_activity_sequence, TRUE, r.created_at
  FROM removed r
  ON CONFLICT (id) DO NOTHING
)
UPDATE loops.threads l
SET ready_at = CASE WHEN l.active_run_id IS NULL
                         AND l.active_connection_id IS NULL
                         AND l.run_expires_at <= clock_timestamp()
                    THEN (SELECT MIN(i.created_at) FROM loops.active_turns i
                           WHERE i.thread_id = l.id AND i.id NOT IN (SELECT id FROM removed))
                    ELSE l.ready_at END,
    updated_at = now()
WHERE l.id IN (SELECT DISTINCT thread_id FROM removed)
