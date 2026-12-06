DELETE FROM runner.checkpoint_purges p
WHERE p.workspace_id = $1 AND p.checkpoint_object_id = ANY($2)
