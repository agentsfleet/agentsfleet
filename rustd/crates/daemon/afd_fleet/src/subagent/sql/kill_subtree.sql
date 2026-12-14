-- Recursively cancels selected subagent lanes (`$1`, verified to be descendants
-- of caller lane `$2`) and every descendant beneath them, returning every
-- cancelled lane ID and any active `(runner_id, run_id)` pairs that must
-- receive `Down::Cancel`.
--
-- $1 target_ids::uuid[] · $2 caller_lane_id · $3 fleet_id · $4 workspace_id ·
-- $5 lane_cancelled · $6 attempt_active · $7 attempt_cancelled · $8 subagent_thread_type
WITH RECURSIVE caller_descendants AS (
    SELECT l.id
      FROM loops.threads l
     WHERE l.parent_thread_id = $2::uuid
       AND l.fleet_id = $3::uuid
       AND l.workspace_id = $4::uuid
       AND l.thread_type = $8::text
    UNION ALL
    SELECT c.id
      FROM loops.threads c
      JOIN caller_descendants cd ON c.parent_thread_id = cd.id
     WHERE c.fleet_id = $3::uuid
       AND c.workspace_id = $4::uuid
       AND c.thread_type = $8::text
), subtree AS (
    SELECT l.id
      FROM loops.threads l
      JOIN caller_descendants cd ON cd.id = l.id
     WHERE l.id = ANY($1::uuid[])
    UNION ALL
    SELECT c.id
      FROM loops.threads c
      JOIN subtree s ON c.parent_thread_id = s.id
     WHERE c.fleet_id = $3::uuid
       AND c.workspace_id = $4::uuid
       AND c.thread_type = $8::text
), locked_lanes AS (
    SELECT l.id, l.parent_thread_id, l.role_name, l.workspace_mode, l.head_checkpoint_id
      FROM loops.threads l
     WHERE l.id IN (SELECT DISTINCT id FROM subtree)
     ORDER BY l.id ASC
       FOR NO KEY UPDATE
), cancelled_lanes AS (
    UPDATE loops.threads l
       SET status = $5::text,
           ready_at = NULL,
           active_run_id = NULL,
           active_connection_id = NULL,
           head_checkpoint_id = NULL,
           fencing_token = l.fencing_token + 1,
           updated_at = now()
      FROM locked_lanes ll
     WHERE l.id = ll.id
    RETURNING l.id
), cancelled_attempts AS (
    UPDATE loops.runs a
       SET status = $7::text,
           settled_at = COALESCE(a.settled_at, now()),
           updated_at = now()
     WHERE a.thread_id IN (SELECT id FROM cancelled_lanes)
       AND a.status = $6::text
    RETURNING a.thread_id, a.id AS run_id, a.runner_id
), cancelled_timers AS (
    UPDATE loops.timers t
       SET cancelled_at = now(),
           updated_at = now()
     WHERE t.thread_id IN (SELECT id FROM cancelled_lanes)
       AND t.cancelled_at IS NULL
       AND t.fired_at IS NULL
    RETURNING t.id
), cleared_inbox AS (
    DELETE FROM loops.active_turns i
     WHERE i.thread_id IN (SELECT id FROM cancelled_lanes)
    RETURNING i.id
)
SELECT cl.id AS thread_id,
       ll.parent_thread_id,
       ll.role_name,
       ll.workspace_mode,
       ca.run_id,
       ca.runner_id,
       ll.head_checkpoint_id AS orphaned_checkpoint_id
  FROM cancelled_lanes cl
  JOIN locked_lanes ll ON ll.id = cl.id
  LEFT JOIN cancelled_attempts ca ON ca.thread_id = cl.id
 ORDER BY cl.id ASC
