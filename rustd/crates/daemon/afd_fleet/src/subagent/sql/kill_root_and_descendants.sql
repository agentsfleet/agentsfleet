-- Cancels the root lane `$1` AND every descendant subagent lane beneath it
-- when the durable task's running time or the tenant wallet exhausts,
-- clearing pending inbox turns and head checkpoints, and returning every active
-- `(runner_id, run_id)` that must receive `Down::Cancel`.
--
-- $1 root_thread_id · $2 lane_cancelled · $3 attempt_active · $4 attempt_cancelled · $5 subagent_thread_type
WITH RECURSIVE tree AS (
    SELECT l.id
      FROM loops.threads l
     WHERE l.id = $1::uuid
    UNION ALL
    SELECT c.id
      FROM loops.threads c
      JOIN tree t ON c.parent_thread_id = t.id
     WHERE c.thread_type = $5::text
) CYCLE id SET is_cycle USING path,
locked_lanes AS (
    SELECT l.id
      FROM loops.threads l
     WHERE l.id IN (SELECT DISTINCT id FROM tree WHERE NOT is_cycle)
     ORDER BY l.id ASC
       FOR NO KEY UPDATE
), cancelled_lanes AS (
    UPDATE loops.threads l
       SET status = $2::text,
           ready_at = NULL,
           active_run_id = NULL,
           active_connection_id = NULL,
           head_checkpoint_id = NULL,
           fencing_token = l.fencing_token + 1,
           updated_at = now()
      FROM locked_lanes ll
     WHERE l.id = ll.id
    RETURNING l.id
), cleared_inbox AS (
    DELETE FROM loops.active_turns a
     WHERE a.thread_id IN (SELECT id FROM cancelled_lanes)
), cancelled_attempts AS (
    UPDATE loops.runs a
       SET status = $4::text,
           settled_at = COALESCE(a.settled_at, now()),
           updated_at = now()
     WHERE a.thread_id IN (SELECT id FROM cancelled_lanes)
       AND a.status = $3::text
    RETURNING a.thread_id, a.id AS run_id, a.runner_id
), cancelled_timers AS (
    UPDATE loops.timers t
       SET cancelled_at = now(),
           updated_at = now()
     WHERE t.thread_id IN (SELECT id FROM cancelled_lanes)
       AND t.cancelled_at IS NULL
       AND t.fired_at IS NULL
    RETURNING t.id
)
SELECT ca.thread_id, ca.run_id, ca.runner_id
  FROM cancelled_attempts ca
 ORDER BY ca.thread_id ASC
