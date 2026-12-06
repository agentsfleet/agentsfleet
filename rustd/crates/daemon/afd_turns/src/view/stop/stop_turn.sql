-- Stop: a person ends one turn of a fleet's thread in one statement. It locks the thread first, as an assignment, a renewal and a report do, so it
-- queues behind any of them rather than deadlocking against one.
--
-- An unsettled turn is cancelled and settled, so no assignment takes it again. When a live run
-- serves it, the run gets its durable cancel mark, and every turn that run serves is
-- cancelled with it: the turn it took as its head and every message it folded in. A turn
-- a run has not taken stays queued. A waiting turn's open approval closes with it.
--
-- A settled turn is left alone: the row names its status, so the caller answers a
-- cancelled turn with its state and refuses any other. No row: no such turn in this
-- workspace and thread.
--
-- The turn is opened as it settles, so history shows the stopped message.
--
-- $1 workspace · $2 thread · $3 turn · $4 the status Stop writes · $5 the active run
-- status · $6 the status a closed approval takes · $7 who it records as its resolver ·
-- $8 the detail it records
WITH target_row AS MATERIALIZED (
  SELECT COALESCE(t.durable_task_id, t.thread_id) AS row_id
  FROM thread.turns t
  WHERE t.id = $3 AND t.thread_id = $2 AND t.workspace_id = $1
), thread AS MATERIALIZED (
  SELECT s.id FROM thread.threads s
  JOIN target_row tr ON s.id = tr.row_id
  FOR NO KEY UPDATE OF s
), target AS MATERIALIZED (
  SELECT t.id, t.sequence, t.status, t.settled_at IS NOT NULL AS settled, t.run_fence,
         t.input_run_id, t.input_fence
  FROM thread.turns t
  CROSS JOIN (SELECT count(*) FROM thread) held
  WHERE t.id = $3 AND t.thread_id = $2 AND t.workspace_id = $1
  FOR UPDATE OF t
), run AS MATERIALIZED (
  -- The live run serving the target: the run that took it as its head under the fence it
  -- stamped, or the run whose conversation folded it in.
  SELECT r.id, r.runner_id, r.turn_id, r.fencing_token
  FROM target t
  JOIN thread.runs r ON r.fleet_id = $2
  WHERE NOT t.settled AND r.status = $5
    AND ((r.turn_id = t.id AND r.fencing_token = COALESCE(t.run_fence, r.fencing_token))
         OR (r.id = t.input_run_id AND r.fencing_token = t.input_fence))
  FOR NO KEY UPDATE OF r
), marked AS (
  UPDATE thread.runs r
  SET cancel_requested_at = COALESCE(r.cancel_requested_at, clock_timestamp()),
      updated_at = now()
  FROM run
  WHERE r.id = run.id
  RETURNING r.id, r.runner_id
), cancelled AS (
  UPDATE thread.turns t
  SET status = $4, settled_at = clock_timestamp(),
      opened_at = COALESCE(t.opened_at, now()),
      updated_at = now()
  FROM target
  WHERE t.thread_id = $2 AND t.settled_at IS NULL AND NOT target.settled
    AND (t.id = target.id OR EXISTS (
      SELECT 1 FROM run
      WHERE (t.id = run.turn_id AND t.run_fence = run.fencing_token)
         OR (t.input_run_id = run.id AND t.input_fence = run.fencing_token)))
  RETURNING t.id
), closed AS (
  UPDATE fleet.approval_gates g
  SET status = $6, resolved_at = clock_timestamp(), resolved_by = $7, detail = $8,
      -- A closed card lets go of its grant, or the grant could never raise another.
      active_grant_id = NULL, updated_at = now()
  FROM cancelled c
  WHERE g.fleet_id = $2 AND g.turn_id = c.id AND g.resolved_at IS NULL
  RETURNING g.id
)
SELECT t.sequence, t.status, t.settled,
       EXISTS (SELECT 1 FROM run) AS running,
       COALESCE((SELECT array_agg(m.runner_id ORDER BY m.id) FROM marked m), '{}') AS runners,
       COALESCE((SELECT array_agg(m.id ORDER BY m.id) FROM marked m), '{}') AS runs,
       (SELECT count(*) FROM cancelled) AS cancelled,
       (SELECT count(*) FROM closed) AS closed
FROM target t
