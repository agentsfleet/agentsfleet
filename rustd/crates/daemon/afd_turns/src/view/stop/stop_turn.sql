-- Stop: ends one turn of a fleet's lane in one statement. Unsettled rows in `loops.active_turns`
-- are atomically moved into `loops.done_turns` with cancelled status, their live attempt is
-- marked for cancellation, and open approvals close with them. A turn that settled `waiting`
-- keeps its row in `loops.done_turns` and has its open question closed. Every other settled
-- row is reported without mutation.
--
-- $1 workspace · $2 fleet · $3 turn · $4 cancelled status · $5 active attempt status ·
-- $6 closed approval status · $7 resolver · $8 detail · $9 waiting status ·
-- $10 question approval type
WITH target_row AS MATERIALIZED (
  SELECT row_id FROM (
    SELECT t.thread_id AS row_id FROM loops.active_turns t
    WHERE t.id = $3 AND t.fleet_id = $2 AND t.workspace_id = $1
    UNION ALL
    SELECT m.thread_id AS row_id FROM loops.done_turns m
    WHERE m.id = $3 AND m.fleet_id = $2 AND m.workspace_id = $1
  ) found
  LIMIT 1
), lane AS MATERIALIZED (
  SELECT s.id FROM loops.threads s
  JOIN target_row tr ON s.id = tr.row_id
  FOR NO KEY UPDATE OF s
), inbox_target AS MATERIALIZED (
  SELECT t.id, t.thread_id, t.sequence, t.status, FALSE AS settled, t.run_fence,
         t.input_run_id, t.input_fence
  FROM loops.active_turns t
  CROSS JOIN (SELECT count(*) FROM lane) held
  WHERE t.id = $3 AND t.fleet_id = $2 AND t.workspace_id = $1
  FOR UPDATE OF t
), target AS MATERIALIZED (
  SELECT id, thread_id, sequence, status, settled, run_fence, input_run_id, input_fence
  FROM inbox_target
  UNION ALL
  SELECT m.id, m.thread_id, m.sequence, m.status, TRUE AS settled, m.run_fence,
         m.input_run_id, m.input_fence
  FROM loops.done_turns m
  CROSS JOIN (SELECT count(*) FROM lane) held
  WHERE m.id = $3 AND m.fleet_id = $2 AND m.workspace_id = $1
    AND NOT EXISTS (SELECT 1 FROM inbox_target)
), run AS MATERIALIZED (
  SELECT r.id, r.runner_id, r.turn_id, r.fencing_token
  FROM target t
  JOIN loops.runs r ON r.fleet_id = $2
  WHERE NOT t.settled AND r.status = $5
    AND ((r.turn_id = t.id AND r.fencing_token = COALESCE(t.run_fence, r.fencing_token))
         OR (r.id = t.input_run_id AND r.fencing_token = t.input_fence))
  FOR NO KEY UPDATE OF r
), marked AS (
  UPDATE loops.runs r
  SET cancel_requested_at = COALESCE(r.cancel_requested_at, clock_timestamp()),
      updated_at = now()
  FROM run
  WHERE r.id = run.id
  RETURNING r.id, r.runner_id
), cancelled_inbox AS (
  DELETE FROM loops.active_turns t
  USING target
  WHERE t.fleet_id = $2 AND t.workspace_id = $1 AND NOT target.settled
    AND (t.id = target.id OR EXISTS (
      SELECT 1 FROM run
      WHERE (t.id = run.turn_id AND t.run_fence = run.fencing_token)
         OR (t.input_run_id = run.id AND t.input_fence = run.fencing_token)))
  RETURNING t.*
), archived AS (
  INSERT INTO loops.done_turns
    (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status,
     producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
     resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
     settled_at, durable_task_id, durable_task_generation, durable_task_activity,
     durable_task_activity_sequence, opening_counted, created_at)
  SELECT c.id, c.sequence, c.thread_id, c.fleet_id, c.workspace_id, c.kind, c.actor, $4,
         c.producer, c.producer_key, c.payload_digest, c.request_json, c.reply_provider, c.reply_address,
         c.resumes_turn_id, c.run_fence, c.input_run_id, c.input_fence,
         COALESCE(c.opened_at, now()), c.interpreted_at, clock_timestamp(),
         c.durable_task_id, c.durable_task_generation, c.durable_task_activity,
         c.durable_task_activity_sequence, (c.opened_at IS NOT NULL), c.created_at
  FROM cancelled_inbox c
  RETURNING id
), locked_lanes AS MATERIALIZED (
  SELECT l.id, l.run_expires_at
  FROM loops.threads l
  WHERE l.id IN (SELECT DISTINCT thread_id FROM cancelled_inbox)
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
                   WHERE i.thread_id = l.id AND i.id NOT IN (SELECT id FROM cancelled_inbox)),
      updated_at = now()
  FROM locked_lanes ll
  WHERE l.id = ll.id
    AND ll.run_expires_at <= (SELECT at FROM lane_clock)
), closed AS (
  UPDATE fleet.approvals g
  SET status = $6, resolved_at = clock_timestamp(),
      resolution = jsonb_build_object('by', $7::text, 'by_name', NULL),
      detail = $8, updated_at = now()
  WHERE g.fleet_id = $2 AND g.workspace_id = $1 AND g.resolved_at IS NULL
    AND (g.turn_id IN (SELECT id FROM archived)
         OR (g.approval_type = $10
             AND g.turn_id = (SELECT t.id FROM target t WHERE t.settled AND t.status = $9)))
  RETURNING g.id, g.turn_id
)
SELECT t.sequence, t.status, t.settled,
       EXISTS (SELECT 1 FROM run) AS running,
       COALESCE((SELECT array_agg(m.runner_id ORDER BY m.id) FROM marked m), '{}') AS runners,
       COALESCE((SELECT array_agg(m.id ORDER BY m.id) FROM marked m), '{}') AS runs,
       (SELECT count(*) FROM archived) AS cancelled,
       COALESCE((SELECT array_agg(c.id ORDER BY c.id) FROM closed c), '{}') AS closed_gates,
       COALESCE((SELECT array_agg(c.turn_id ORDER BY c.id) FROM closed c), '{}') AS closed_gate_turns,
       (SELECT count(*) FROM fleet.approvals g
         WHERE g.fleet_id = $2 AND g.resolved_at IS NULL
           AND g.id NOT IN (SELECT id FROM closed)) AS pending_approvals,
       t.settled AND EXISTS (
         SELECT 1 FROM fleet.approvals g
         WHERE g.fleet_id = $2 AND g.turn_id = t.id AND g.status = $6
           AND g.resolution ->> 'by' = $7
       ) AS stopped_before
FROM target t
