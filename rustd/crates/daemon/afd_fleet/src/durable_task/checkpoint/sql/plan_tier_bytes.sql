SELECT
    COALESCE(SUM(o.accounted_bytes) FILTER (WHERE o.kind <> 'build_cache'), 0)::BIGINT AS required_accounted_bytes,
    COALESCE(SUM(o.plaintext_size) FILTER (WHERE o.kind = 'build_cache'), 0)::BIGINT AS cache_plaintext_bytes
FROM (
    SELECT checkpoint_object_id, workspace_id
    FROM runner.checkpoint_object_refs
    WHERE checkpoint_id = $1
    UNION ALL
    SELECT checkpoint_object_id, workspace_id
    FROM runner.checkpoint_object_refs
    WHERE checkpoint_base_id = $2
) r
JOIN runner.checkpoint_objects o
  ON o.id = r.checkpoint_object_id
 AND o.workspace_id = r.workspace_id
 AND o.owner_checkpoint_id = $3
