UPDATE fleet.tasks
SET status = $4, resource_version = resource_version + 1,
    generation = generation + 1,
    stop_generation = stop_generation + $5,
    terminal_at = CASE WHEN $6 THEN now() ELSE terminal_at END,
    checkpoint_cleanup_at = CASE WHEN checkpoint_sequence IS NOT NULL THEN clock_timestamp() ELSE checkpoint_cleanup_at END,
    updated_at = now()
WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
  AND resource_version = $7
RETURNING id, reply->>'provider' AS reply_provider, reply->>'address' AS reply_address
