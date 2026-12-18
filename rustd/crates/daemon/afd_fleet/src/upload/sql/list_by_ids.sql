SELECT id, name, media_type, size_bytes, sha256, bucket_reference, stored_at
FROM fleet.uploads
WHERE workspace_id = $1
  AND fleet_id = $2
  AND id = ANY($3)
  AND (NOT $4 OR stored_at IS NOT NULL)
