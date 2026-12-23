SELECT id, start_byte, size_bytes, sha256, bucket_reference FROM fleet.artifact_blocks
WHERE artifact_id=$1 AND workspace_id=$2 ORDER BY start_byte
