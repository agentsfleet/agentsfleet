-- Probe either an in-flight report (`settled_at IS NULL`) or a settled artifact binding (`settled_at IS NOT NULL`) in one lookup.
WITH run AS (
    SELECT id, workspace_id, fleet_id, turn_id, fencing_token, settled_at
    FROM loops.runs
    WHERE id = $1 AND runner_id = $2 AND fencing_token = $3 AND cancel_requested_at IS NULL
)
SELECT TRUE AS preparing,
       0::bigint AS received_bytes,
       FALSE AS ready,
       FALSE AS interrupted,
       FALSE AS cancelled,
       FALSE AS expired
FROM run r
JOIN loops.active_turns a ON a.id = r.turn_id AND a.run_fence = r.fencing_token
WHERE r.settled_at IS NULL
UNION ALL
SELECT FALSE AS preparing,
       f.received_bytes,
       f.stored_at IS NOT NULL AS ready,
       f.interrupted_at IS NOT NULL AS interrupted,
       f.cancelled_at IS NOT NULL AS cancelled,
       COALESCE(f.expires_at <= statement_timestamp(), FALSE) AS expired
FROM run r
JOIN loops.done_turns d ON d.id = r.turn_id AND d.run_fence = r.fencing_token
    AND d.workspace_id = r.workspace_id AND d.fleet_id = r.fleet_id
    AND d.opened_at IS NOT NULL AND d.failure_reason IS NULL AND d.answer_text IS NOT NULL
JOIN fleet.artifacts f ON f.turn_id = d.id AND f.run_fence = d.run_fence
    AND f.run_id = r.id AND f.slot = $4 AND f.workspace_id = d.workspace_id AND f.fleet_id = d.fleet_id
WHERE r.settled_at IS NOT NULL
