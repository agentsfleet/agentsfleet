UPDATE runner.checkpoint_bases b SET retired_at = clock_timestamp(), updated_at = now()
WHERE b.workspace_id = $1 AND b.repository = $2 AND b.ready_at IS NULL AND b.retired_at IS NULL
  AND NOT EXISTS (SELECT 1 FROM runner.checkpoints c WHERE c.checkpoint_base_id = b.id AND c.abandoned_at IS NULL
                    AND c.expires_at > clock_timestamp())
