SELECT f.reference, f.size_bytes, f.bucket_reference, f.part_sha256
FROM fleet.artifacts f JOIN loops.done_turns d ON d.id=f.turn_id AND d.run_fence=f.run_fence
    AND d.workspace_id=f.workspace_id AND d.fleet_id=f.fleet_id
WHERE f.workspace_id=$1 AND f.fleet_id=$2 AND f.turn_id=$3 AND f.id=$4
    AND f.stored_at IS NOT NULL AND f.cancelled_at IS NULL
    AND d.opened_at IS NOT NULL AND d.failure_reason IS NULL AND d.answer_text IS NOT NULL
