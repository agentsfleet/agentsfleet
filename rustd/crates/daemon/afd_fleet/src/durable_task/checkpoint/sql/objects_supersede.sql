DELETE FROM runner.checkpoint_objects o
WHERE o.workspace_id = $1
  AND o.repository IS NOT DISTINCT FROM $2
  AND o.scope_id IS NOT DISTINCT FROM $3
  AND o.content_identity = ANY($4::text[])
  AND o.tombstoned_at IS NULL AND o.verified_at IS NULL
  AND NOT (o.owner_checkpoint_id = $5 AND o.owner_run_id = $6 AND o.owner_fence = $7)
  AND NOT EXISTS (
      SELECT 1 FROM runner.checkpoint_pins p
      WHERE p.checkpoint_id = o.owner_checkpoint_id AND p.kind = $8
        AND p.released_at IS NULL AND p.expires_at > clock_timestamp())
