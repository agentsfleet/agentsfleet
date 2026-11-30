-- The turns that own a workspace's generations, held before any generation is deleted: a
-- capture holds its turn, then its plan, and the delete clears a turn's head.
SELECT t.id FROM thread.turns t
WHERE t.workspace_id = $1
  AND t.id IN (SELECT c.turn_id FROM runner.checkpoints c WHERE c.workspace_id = $1)
ORDER BY t.id FOR UPDATE OF t
