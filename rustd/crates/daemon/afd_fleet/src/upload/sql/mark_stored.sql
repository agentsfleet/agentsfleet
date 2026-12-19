UPDATE fleet.uploads
SET stored_at = COALESCE(stored_at, now()),
    updated_at = now()
WHERE id = $1
  AND workspace_id = $2
  AND fleet_id = $3
RETURNING id
