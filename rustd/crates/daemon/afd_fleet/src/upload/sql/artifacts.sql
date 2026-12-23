SELECT f.workspace_id, f.id, f.turn_id, f.reference, f.sha256, f.size_bytes, f.received_bytes,
    f.stored_at IS NOT NULL AS ready, f.interrupted_at IS NOT NULL AS interrupted,
    f.cancelled_at IS NOT NULL AS cancelled, f.expires_at <= now() AS expired
FROM fleet.artifacts f
JOIN loops.done_turns d ON d.id = f.turn_id AND d.run_fence = f.run_fence
  AND d.workspace_id = f.workspace_id AND d.fleet_id = f.fleet_id
WHERE f.workspace_id = $1 AND f.fleet_id = $2 AND f.turn_id = ANY($3)
  AND d.opened_at IS NOT NULL AND d.failure_reason IS NULL AND d.answer_text IS NOT NULL
ORDER BY f.turn_id, f.slot
