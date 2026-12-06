-- Turn $1's ready generations, its head $2's delta chain counted once, as the head.
SELECT count(*)
FROM runner.checkpoints
WHERE turn_id = $1 AND ready_at IS NOT NULL
  AND id NOT IN (SELECT id FROM runner.checkpoint_chain($2) WHERE depth > 0)
