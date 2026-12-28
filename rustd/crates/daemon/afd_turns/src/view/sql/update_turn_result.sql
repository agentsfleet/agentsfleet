-- Atomically closes and archives a completed turn from `loops.active_turns` to `loops.done_turns`.
--
-- $1 fleet · $2 event · $3 new status · $4 response text · $5 tokens · $6 wall ms ·
-- $7 failure reason · $8 guarded status · $9 failure detail · $10 pending gate status ·
-- $11 tool calls JSON text, or NULL · $12 waiting status · $13 continuation kind
WITH removed AS (
  DELETE FROM loops.active_turns a
  WHERE a.fleet_id = $1 AND a.id = $2 AND a.status = $8
  RETURNING a.*
), closed AS (
  INSERT INTO loops.done_turns
    (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status,
     producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
     answer_text, tool_calls, token_count, wall_ms, failure_reason, failure_detail,
     resumes_turn_id, root_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
     settled_at, durable_task_id, durable_task_generation, durable_task_activity,
     durable_task_activity_sequence, opening_counted, created_at)
  SELECT r.id, r.sequence, r.thread_id, r.fleet_id, r.workspace_id, r.kind, r.actor, $3,
         r.producer, r.producer_key, r.payload_digest, r.request_json, r.reply_provider, r.reply_address,
         $4, $11::jsonb, $5, $6, $7, $9,
         r.resumes_turn_id, r.root_turn_id, r.run_fence, r.input_run_id, r.input_fence,
         COALESCE(r.opened_at, now()), r.interpreted_at, clock_timestamp(),
         r.durable_task_id, r.durable_task_generation, r.durable_task_activity,
         r.durable_task_activity_sequence, (r.opened_at IS NOT NULL), r.created_at
  FROM removed r
  RETURNING fleet_id, id AS turn_id, workspace_id, actor, kind AS event_type,
            status, token_count, wall_ms, failure_reason, failure_detail,
            resumes_turn_id, durable_task_id, created_at, settled_at AS updated_at
), locked_lanes AS MATERIALIZED (
  SELECT l.id, l.run_expires_at
  FROM loops.threads l
  WHERE l.id IN (SELECT DISTINCT thread_id FROM removed)
    AND l.active_run_id IS NULL
    AND l.active_connection_id IS NULL
  ORDER BY l.id
  FOR NO KEY UPDATE OF l
), lane_clock AS MATERIALIZED (
  SELECT clock_timestamp() AS at
  FROM (SELECT count(*) FROM locked_lanes) _locked
), refreshed_lanes AS (
  UPDATE loops.threads l
  SET ready_at = (SELECT MIN(i.created_at) FROM loops.active_turns i
                   WHERE i.thread_id = l.id AND i.id NOT IN (SELECT id FROM removed)),
      updated_at = now()
  FROM locked_lanes ll
  WHERE l.id = ll.id
    AND ll.run_expires_at <= (SELECT at FROM lane_clock)
)
SELECT c.fleet_id, c.turn_id, c.workspace_id,
       c.actor, c.event_type, c.status, c.token_count, c.wall_ms,
       c.failure_reason, c.failure_detail, NULL::jsonb AS effort_fallback, c.resumes_turn_id,
       c.durable_task_id, dt.title AS durable_task_title,
       c.created_at, c.updated_at,
       (SELECT SUM(charge.charged_nanos)::bigint
          FROM billing.usage_events charge
         WHERE charge.turn_id = c.turn_id
           AND charge.fleet_id = c.fleet_id) AS cost_nanos,
       f.status AS fleet_status,
       (SELECT COUNT(*) FROM fleet.approvals g
         WHERE g.fleet_id = c.fleet_id AND g.status = $10) AS pending_approvals,
       COALESCE((SELECT k.event_count FROM fleet.activity_counters k
                  WHERE k.fleet_id = c.fleet_id), 0) AS event_count,
       COALESCE((SELECT k.budget_used_nanos FROM fleet.activity_counters k
                  WHERE k.fleet_id = c.fleet_id), 0) AS budget_used_nanos,
       CASE WHEN c.status = $12 THEN (
         SELECT sub.id FROM (
           (SELECT a.id, a.created_at FROM loops.active_turns a
             WHERE a.fleet_id = c.fleet_id AND a.resumes_turn_id = c.turn_id
               AND a.resumes_turn_id IS NOT NULL AND a.kind = $13
             ORDER BY a.created_at ASC, a.id ASC LIMIT 1)
           UNION ALL
           (SELECT d.id, d.created_at FROM loops.done_turns d
             WHERE d.fleet_id = c.fleet_id AND d.resumes_turn_id = c.turn_id
               AND d.resumes_turn_id IS NOT NULL AND d.kind = $13
             ORDER BY d.created_at ASC, d.id ASC LIMIT 1)
         ) sub ORDER BY sub.created_at ASC, sub.id ASC LIMIT 1
       ) END AS continued_by_turn_id
FROM closed c
JOIN fleet.fleets f ON f.id = c.fleet_id
LEFT JOIN fleet.tasks dt ON dt.id = c.durable_task_id AND dt.fleet_id = c.fleet_id AND dt.workspace_id = c.workspace_id
