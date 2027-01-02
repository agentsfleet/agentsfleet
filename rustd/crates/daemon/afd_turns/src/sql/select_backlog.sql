-- $1 generation-bound producers · $2 question-answer producer
SELECT count(*) AS waiting,
       statement_timestamp() - min(a.created_at) AS oldest_age
FROM loops.active_turns a
-- Admitted turns: an activity receipt has no producer.
WHERE a.producer IS NOT NULL
  AND (a.producer <> ALL($1::text[]) OR a.durable_task_generation IS NULL OR EXISTS (
    SELECT 1 FROM fleet.tasks t WHERE t.id = a.durable_task_id AND t.fleet_id = a.fleet_id
      AND t.workspace_id = a.workspace_id AND t.generation = a.durable_task_generation
      AND t.terminal_at IS NULL))
  -- A held answer cannot drain until the last card on the asking turn
  -- resolves. Charging it now can prevent that final answer from landing.
  AND NOT (
    a.producer = $2 AND a.durable_task_generation IS NOT NULL AND EXISTS (
      SELECT 1 FROM fleet.approvals g
      WHERE g.fleet_id = a.fleet_id AND g.workspace_id = a.workspace_id
        AND g.turn_id = a.resumes_turn_id AND g.resolved_at IS NULL
    ))
