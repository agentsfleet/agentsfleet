-- The report holds the task lock. Copy the assessed generation before it moves.
INSERT INTO fleet.task_assessments (
    id, durable_task_id, fleet_id, workspace_id, generation, stop_generation,
    goal_hash, covered_input_sequence, confirmed_commit_sequence, checkpoint_id,
    status, reason, created_at
)
SELECT c.id, t.id, t.fleet_id, t.workspace_id, t.generation, t.stop_generation,
       t.goal_hash, t.covered_input_sequence, t.confirmed_commit_sequence, t.checkpoint_id,
       $4, $5, now()
FROM fleet.tasks t
JOIN runner.decision_calls c
  ON c.durable_task_id = t.id AND c.durable_task_generation = t.generation
 AND c.fleet_id = t.fleet_id AND c.workspace_id = t.workspace_id
WHERE t.id = $1 AND c.id = $2 AND c.original_run_id = $3
RETURNING id
