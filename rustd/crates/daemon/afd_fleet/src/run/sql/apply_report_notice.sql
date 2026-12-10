-- Finalizes a durable-task report turn from `exec.inbox` into append-only `exec.messages`
-- inside the report's transaction, applying any settlement notice without mutating
-- `exec.messages`, recomputing `exec.lanes.ready_at`, and updating pending delivery text.
--
-- $1 fleet · $2 turn · $3 final answer text · $4 delivery id · $5 delivery receipt ·
-- $6 allowed providers · $7 outcome status · $8 tokens · $9 wall_ms ·
-- $10 failure_reason · $11 failure_detail · $12 resolved tool_calls JSON ·
-- $13 open event status (RECEIVED) · $14 update_delivery (true when a notice replaced answer) ·
-- $15 quiet output mode (`'quiet_ok'`) · $16 quiet_suppressed (`boolean`) · $17 proactive producers (`text[]`)
WITH removed AS (
  DELETE FROM exec.inbox a
  WHERE a.fleet_id = $1 AND a.id = $2
  RETURNING a.*
), archived AS (
  INSERT INTO exec.messages
    (id, sequence, lane_id, fleet_id, workspace_id, kind, actor, status,
     producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
     answer_text, tool_calls, token_count, wall_ms, failure_reason, failure_detail,
     resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
     settled_at, durable_task_id, durable_task_generation, durable_task_activity,
     durable_task_activity_sequence, opening_counted, created_at)
  SELECT r.id, r.sequence, r.lane_id, r.fleet_id, r.workspace_id, r.kind, r.actor,
         CASE WHEN r.status = $13 THEN $7 ELSE r.status END,
         r.producer, r.producer_key, r.payload_digest, r.request_json, r.reply_provider, r.reply_address,
         CASE WHEN r.status = $13 THEN $3::text ELSE NULL END,
         CASE WHEN r.status = $13 THEN $12::jsonb ELSE NULL END,
         CASE WHEN r.status = $13 THEN $8::bigint ELSE NULL END,
         CASE WHEN r.status = $13 THEN $9::bigint ELSE NULL END,
         CASE WHEN r.status = $13 THEN $10::text ELSE NULL END,
         CASE WHEN r.status = $13 THEN $11::text ELSE NULL END,
         r.resumes_turn_id, r.run_fence, r.input_run_id, r.input_fence,
         COALESCE(r.opened_at, now()), r.interpreted_at, clock_timestamp(),
         r.durable_task_id, r.durable_task_generation, r.durable_task_activity,
         r.durable_task_activity_sequence, (r.opened_at IS NOT NULL), r.created_at
  FROM removed r
  RETURNING id, lane_id, fleet_id, workspace_id, producer, reply_provider, reply_address, opened_at
), refreshed_lanes AS (
  UPDATE exec.lanes l
  SET ready_at = CASE WHEN l.active_attempt_id IS NULL
                           AND l.active_conn_id IS NULL
                           AND l.run_expires_at <= clock_timestamp()
                      THEN (SELECT MIN(i.created_at) FROM exec.inbox i
                             WHERE i.lane_id = l.id AND i.id NOT IN (SELECT id FROM removed))
                      ELSE l.ready_at END,
      updated_at = now()
  WHERE l.id IN (SELECT DISTINCT lane_id FROM removed)
), owed AS (
  INSERT INTO thread.deliveries AS o
    (id, fleet_id, workspace_id, provider, destination, turn_id, answer,
     receipt, claim_expires_at, delivered_at, attempt_count, created_at, updated_at)
  SELECT $4, a.fleet_id, a.workspace_id,
         COALESCE(a.reply_provider, f.output_provider),
         CASE WHEN a.reply_provider IS NOT NULL THEN a.reply_address ELSE f.output_address END,
         a.id,
         $3, $5, clock_timestamp(), NULL, 0, now(), now()
  FROM archived a
  JOIN fleet.fleets f ON f.id = a.fleet_id
  WHERE $14::boolean
    AND (
      (a.reply_provider IS NOT NULL AND a.reply_provider = ANY($6::text[]))
      OR (
        a.reply_provider IS NULL
        AND a.producer = ANY($17::text[])
        AND f.output_provider = ANY($6::text[])
        AND f.output_address IS NOT NULL
        AND NOT (f.output_mode = $15::text AND $16::boolean)
      )
    )
  ON CONFLICT ON CONSTRAINT uq_deliveries_fleet_id_turn_id
  DO UPDATE SET answer = EXCLUDED.answer, updated_at = now()
  WHERE o.delivered_at IS NULL
)
SELECT count(*) FROM archived WHERE opened_at IS NOT NULL
