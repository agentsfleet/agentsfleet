-- Reads the currently stored check runs for an active wait on `$1` within workspace `$3`.
-- $1 task_id · $2 wait_head · $3 workspace_id
SELECT wait_state->'checks'
  FROM fleet.tasks
 WHERE id = $1
   AND wait_head = $2
   AND workspace_id = $3
   AND wait_head IS NOT NULL
   AND wait_cancelled_at IS NULL
