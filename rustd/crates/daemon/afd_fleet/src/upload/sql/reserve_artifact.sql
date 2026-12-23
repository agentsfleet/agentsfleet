-- One round trip regardless of the number of links. Only the reporting
-- runner may reserve, while it owns the live chat and the thread fence.
WITH lease AS (
    SELECT r.id, r.workspace_id, r.fleet_id, r.turn_id FROM loops.runs r
    JOIN loops.threads t ON t.id = r.thread_id AND t.active_run_id = r.id
    JOIN loops.active_turns a ON a.id = r.turn_id AND a.thread_id = t.id
    WHERE r.id = $1 AND r.runner_id = $2 AND r.fencing_token = $3
      AND t.fencing_token = $3 AND a.run_fence = $3
      AND r.thread_id = r.fleet_id AND r.settled_at IS NULL AND r.cancel_requested_at IS NULL
    FOR NO KEY UPDATE OF t, a, r
)
INSERT INTO fleet.artifacts (id, workspace_id, fleet_id, turn_id, run_id, run_fence,
    slot, call_number, reference, size_bytes, sha256, expires_at)
SELECT ids[x.ordinality], lease.workspace_id, lease.fleet_id, lease.turn_id,
    lease.id, $3, x.slot, x.call_number, x.reference, x.size_bytes, x.sha256, $6
FROM lease CROSS JOIN (SELECT $4::uuid[] AS ids) b
CROSS JOIN ROWS FROM (jsonb_to_recordset($5::jsonb) AS
    (slot bigint, call_number bigint, reference text, size_bytes bigint, sha256 text))
    WITH ORDINALITY AS x
ON CONFLICT DO NOTHING
