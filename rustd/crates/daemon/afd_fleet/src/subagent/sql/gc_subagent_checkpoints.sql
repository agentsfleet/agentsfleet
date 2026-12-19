-- Deletes unreferenced, unpinned leaf subagent checkpoints within workspace $2.
-- Deleting a checkpoint cascades its `runner.checkpoint_object_refs`, allowing
-- the orphan sweep to reclaim unreferenced `runner.checkpoint_objects`.
DELETE FROM runner.checkpoints c
 WHERE c.id = ANY($1::uuid[])
   AND c.workspace_id = $2::uuid
   AND NOT EXISTS (
       SELECT 1 FROM loops.threads l WHERE l.head_checkpoint_id = c.id
   )
   AND NOT EXISTS (
       SELECT 1 FROM runner.checkpoint_heads h WHERE h.head_checkpoint_id = c.id
   )
   AND NOT EXISTS (
       SELECT 1 FROM runner.checkpoint_pins p
        WHERE p.checkpoint_id = c.id
          AND p.released_at IS NULL
          AND p.expires_at > clock_timestamp()
   )
   AND NOT EXISTS (
       SELECT 1 FROM runner.checkpoints child
        WHERE child.parent_checkpoint_id = c.id
          AND child.workspace_id = c.workspace_id
   )
