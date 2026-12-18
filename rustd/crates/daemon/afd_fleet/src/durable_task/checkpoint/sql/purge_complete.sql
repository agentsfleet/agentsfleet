DELETE FROM runner.checkpoint_purges p
USING UNNEST($2::uuid[], $3::timestamptz[]) AS claimed(checkpoint_object_id, updated_at)
WHERE p.workspace_id = $1
  AND p.checkpoint_object_id = claimed.checkpoint_object_id
  AND p.updated_at = claimed.updated_at
