-- No active lease can write payloads. A later turn may already own the thread.
SELECT r.workspace_id, f.id, f.turn_id, f.reference, f.size_bytes, f.sha256, f.received_bytes,
    f.multipart_id, f.bucket_reference, f.stored_at, f.interrupted_at IS NOT NULL AS interrupted,
    f.cancelled_at IS NOT NULL AS cancelled, COALESCE(f.expires_at <= now(), false) AS expired
FROM loops.runs r
JOIN loops.done_turns d ON d.id = r.turn_id AND d.run_fence = r.fencing_token
    AND d.workspace_id = r.workspace_id AND d.fleet_id = r.fleet_id
    AND d.opened_at IS NOT NULL AND d.failure_reason IS NULL AND d.answer_text IS NOT NULL
JOIN fleet.artifacts f ON f.turn_id = d.id AND f.run_fence = d.run_fence
    AND f.run_id = r.id AND f.slot = $4 AND f.workspace_id = d.workspace_id AND f.fleet_id = d.fleet_id
WHERE r.id = $1 AND r.runner_id = $2 AND r.fencing_token = $3 AND r.cancel_requested_at IS NULL
    AND r.settled_at IS NOT NULL
