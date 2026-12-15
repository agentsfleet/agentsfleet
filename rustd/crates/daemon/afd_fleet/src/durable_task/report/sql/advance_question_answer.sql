-- Advances any never-issued approval/question continuation queued for this asking turn
-- (for example, auto-approved by connection consent before the waiting run reported)
-- to the task's next generation so it stays claimable after `transition.sql` bumps generation.
-- Skips stale generations, continuations for other turns, and turns that still have open approvals.
--
-- $1 durable_task_id · $2 fleet_id · $3 workspace_id · $4 next_generation ·
-- $5 producer (`question_answer`) · $6 current_generation · $7 asking_turn_id
UPDATE loops.active_turns a
SET durable_task_generation = $4,
    updated_at = now()
WHERE a.durable_task_id = $1
  AND a.fleet_id = $2
  AND a.workspace_id = $3
  AND a.producer = $5
  AND a.durable_task_generation = $6
  AND (
      a.resumes_turn_id = $7
      OR a.request_json ->> 'asked_turn_id' = $7::text
  )
  AND NOT EXISTS (
      SELECT 1 FROM fleet.approvals g
      WHERE g.fleet_id = $2 AND g.turn_id = $7 AND g.resolved_at IS NULL
  )
  AND NOT EXISTS (
      SELECT 1 FROM loops.runs l
      WHERE l.fleet_id = a.fleet_id AND l.turn_id = a.id
  )
RETURNING a.id
