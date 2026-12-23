SELECT f.id, f.reference AS name, f.media_type, f.size_bytes, f.sha256, f.bucket_reference, f.stored_at
FROM fleet.artifacts f
JOIN loops.done_turns d ON d.id = f.turn_id AND d.run_fence = f.run_fence
  AND d.workspace_id = f.workspace_id AND d.fleet_id = f.fleet_id
WHERE f.workspace_id = $1 AND f.fleet_id = $2 AND f.turn_id = $3 AND f.id = $4
  AND d.opened_at IS NOT NULL AND d.failure_reason IS NULL AND d.answer_text IS NOT NULL
