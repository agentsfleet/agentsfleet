-- The turn checkpoint heads that own a workspace's generations, held before any
-- generation is deleted: a capture holds its head, then its plan, and the delete clears a head.
SELECT ch.turn_id AS id FROM runner.checkpoint_heads ch
WHERE ch.workspace_id = $1
  AND ch.turn_id IN (SELECT c.turn_id FROM runner.checkpoints c WHERE c.workspace_id = $1)
ORDER BY ch.turn_id FOR UPDATE OF ch
