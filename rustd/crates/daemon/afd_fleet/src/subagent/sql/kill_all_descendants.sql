-- Recursively cancels every descendant subagent lane beneath caller lane `$1`
-- (used by `manage_subagents(action: "kill_all")`), returning cancelled lanes
-- and active `(runner_id, run_id)` pairs needing `Down::Cancel`.
--
-- $1 caller_lane_id · $2 fleet_id · $3 workspace_id ·
-- $4 lane_cancelled · $5 attempt_active · $6 attempt_cancelled
WITH RECURSIVE subtree AS (
    SELECT l.id
      FROM exec.lanes l
     WHERE l.parent_lane_id = $1::uuid
       AND l.fleet_id = $2::uuid
       AND l.workspace_id = $3::uuid
    UNION ALL
    SELECT c.id
      FROM exec.lanes c
      JOIN subtree s ON c.parent_lane_id = s.id
     WHERE c.fleet_id = $2::uuid
       AND c.workspace_id = $3::uuid
), locked_lanes AS (
    SELECT l.id, l.parent_lane_id, l.role_name, l.workspace_mode, l.head_checkpoint_id
      FROM exec.lanes l
     WHERE l.id IN (SELECT DISTINCT id FROM subtree)
     ORDER BY l.id ASC
       FOR NO KEY UPDATE
), cancelled_lanes AS (
    UPDATE exec.lanes l
       SET status = $4::text,
           ready_at = NULL,
           active_attempt_id = NULL,
           active_conn_id = NULL,
           head_checkpoint_id = NULL,
           fencing_token = l.fencing_token + 1,
           updated_at = now()
      FROM locked_lanes ll
     WHERE l.id = ll.id
    RETURNING l.id
), cancelled_attempts AS (
    UPDATE exec.attempts a
       SET status = $6::text,
           settled_at = COALESCE(a.settled_at, now()),
           updated_at = now()
     WHERE a.lane_id IN (SELECT id FROM cancelled_lanes)
       AND a.status = $5::text
    RETURNING a.lane_id, a.id AS run_id, a.runner_id
), cancelled_timers AS (
    UPDATE thread.timers t
       SET cancelled_at = now(),
           updated_at = now()
     WHERE t.thread_id IN (SELECT id FROM cancelled_lanes)
       AND t.cancelled_at IS NULL
       AND t.fired_at IS NULL
    RETURNING t.id
), cleared_inbox AS (
    DELETE FROM exec.inbox i
     WHERE i.lane_id IN (SELECT id FROM cancelled_lanes)
    RETURNING i.id
)
SELECT cl.id AS lane_id,
       ll.parent_lane_id,
       ll.role_name,
       ll.workspace_mode,
       ca.run_id,
       ca.runner_id,
       ll.head_checkpoint_id AS orphaned_checkpoint_id
  FROM cancelled_lanes cl
  JOIN locked_lanes ll ON ll.id = cl.id
  LEFT JOIN cancelled_attempts ca ON ca.lane_id = cl.id
 ORDER BY cl.id ASC
