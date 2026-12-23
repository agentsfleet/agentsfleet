-- Recheck the run under the thread lock. The slot records answer order
-- independently of concurrent transfers. An identical replay can only recover the original object.
WITH lease AS (
    SELECT r.id FROM loops.runs r
    JOIN loops.threads t ON t.id = r.thread_id AND t.active_run_id = r.id
    JOIN loops.active_turns a ON a.id = r.turn_id AND a.thread_id = t.id
    WHERE r.id = $5 AND r.workspace_id = $2 AND r.fleet_id = $3 AND r.turn_id = $4
      AND r.fencing_token = $6 AND t.fencing_token = $6 AND a.run_fence = $6
      AND r.settled_at IS NULL AND r.cancel_requested_at IS NULL
    FOR NO KEY UPDATE OF t, a, r
)
INSERT INTO fleet.artifacts AS f
    (id, workspace_id, fleet_id, turn_id, run_id, run_fence, slot, call_number,
     reference, media_type, size_bytes, sha256, bucket_reference)
SELECT $1, $2, $3, $4, lease.id, $6, $7, $8, $9, $10, $11, $12, $13 FROM lease
ON CONFLICT (turn_id, run_fence, slot) DO UPDATE SET id = f.id
WHERE f.run_id = EXCLUDED.run_id AND f.call_number = EXCLUDED.call_number
  AND f.reference = EXCLUDED.reference AND f.sha256 = EXCLUDED.sha256
  AND f.size_bytes = EXCLUDED.size_bytes AND f.bucket_reference = EXCLUDED.bucket_reference
RETURNING id, reference AS name, media_type, size_bytes, sha256, bucket_reference, stored_at
