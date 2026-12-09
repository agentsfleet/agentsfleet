-- Cancels the root lane `$1` AND every descendant subagent lane beneath it
-- when cumulative durable-task `max_model_nanos` or tenant wallet exhausts,
-- returning every active `(runner_id, run_id)` that must receive `Down::Cancel`.
--
-- $1 root_lane_id · $2 lane_cancelled · $3 attempt_active · $4 attempt_cancelled
WITH RECURSIVE tree AS (
    SELECT l.id
      FROM exec.lanes l
     WHERE l.id = $1::uuid
    UNION ALL
    SELECT c.id
      FROM exec.lanes c
      JOIN tree t ON c.parent_lane_id = t.id
), locked_lanes AS (
    SELECT l.id
      FROM exec.lanes l
     WHERE l.id IN (SELECT DISTINCT id FROM tree)
     ORDER BY l.id ASC
       FOR NO KEY UPDATE
), cancelled_lanes AS (
    UPDATE exec.lanes l
       SET status = $2::text,
           ready_at = NULL,
           active_attempt_id = NULL,
           active_conn_id = NULL,
           fencing_token = l.fencing_token + 1,
           updated_at = now()
      FROM locked_lanes ll
     WHERE l.id = ll.id
    RETURNING l.id
), cancelled_attempts AS (
    UPDATE exec.attempts a
       SET status = $4::text,
           settled_at = COALESCE(a.settled_at, now()),
           updated_at = now()
     WHERE a.lane_id IN (SELECT id FROM cancelled_lanes)
       AND a.status = $3::text
    RETURNING a.lane_id, a.id AS run_id, a.runner_id
), cancelled_timers AS (
    UPDATE thread.timers t
       SET cancelled_at = now(),
           updated_at = now()
     WHERE t.thread_id IN (SELECT id FROM cancelled_lanes)
       AND t.cancelled_at IS NULL
       AND t.fired_at IS NULL
    RETURNING t.id
)
SELECT ca.lane_id, ca.run_id, ca.runner_id
  FROM cancelled_attempts ca
 ORDER BY ca.lane_id ASC
