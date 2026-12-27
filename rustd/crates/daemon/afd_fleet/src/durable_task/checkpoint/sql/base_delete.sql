DELETE FROM runner.checkpoint_bases b
WHERE b.id = ANY($1)
  AND b.workspace_id = $2
  AND b.updated_at <= statement_timestamp() - make_interval(secs => $3)
  AND NOT EXISTS (SELECT 1 FROM runner.checkpoints c WHERE c.checkpoint_base_id = b.id)
