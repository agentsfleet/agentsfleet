-- Advances any never-issued approval/question continuation queued on this task lane
-- (for example, auto-approved by connection consent before the waiting run reported)
-- to the task's next generation so it stays claimable after `transition.sql` bumps generation.
--
-- $1 durable_task_id · $2 fleet_id · $3 workspace_id · $4 next_generation · $5 producer (`question_answer`)
UPDATE loops.active_turns a
SET durable_task_generation = $4,
    updated_at = now()
WHERE a.durable_task_id = $1
  AND a.fleet_id = $2
  AND a.workspace_id = $3
  AND a.producer = $5
  AND NOT EXISTS (
      SELECT 1 FROM loops.runs l
      WHERE l.fleet_id = a.fleet_id AND l.turn_id = a.id
  )
RETURNING a.id
