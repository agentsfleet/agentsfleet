SELECT id, name, media_type, size_bytes, sha256, bucket_reference, stored_at
FROM fleet.uploads
WHERE workspace_id = $1
  AND fleet_id = $2
  AND stored_at IS NOT NULL
ORDER BY id ASC
