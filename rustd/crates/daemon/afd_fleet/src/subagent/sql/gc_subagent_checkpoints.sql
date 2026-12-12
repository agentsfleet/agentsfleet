-- Deletes unreferenced subagent checkpoints so their `runner.checkpoint_objects`
-- refs drop and enqueue remote purges in `runner.checkpoint_purges`.
DELETE FROM runner.checkpoints c
 WHERE c.id = ANY($1::uuid[])
   AND NOT EXISTS (
       SELECT 1 FROM loops.threads l WHERE l.head_checkpoint_id = c.id
   )
   AND NOT EXISTS (
       SELECT 1 FROM runner.checkpoint_heads h WHERE h.head_checkpoint_id = c.id
   )
