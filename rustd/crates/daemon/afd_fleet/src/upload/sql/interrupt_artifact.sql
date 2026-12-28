-- Atomically authorize the settled artifact binding and mark it interrupted when still uploading.
WITH target AS MATERIALIZED (
    SELECT f.id,
           f.received_bytes,
           f.stored_at IS NOT NULL AS ready,
           f.interrupted_at IS NOT NULL AS interrupted,
           f.cancelled_at IS NOT NULL AS cancelled,
           f.expires_at
    FROM loops.runs r
    JOIN loops.done_turns d ON d.id = r.turn_id AND d.run_fence = r.fencing_token
        AND d.workspace_id = r.workspace_id AND d.fleet_id = r.fleet_id
        AND d.opened_at IS NOT NULL AND d.failure_reason IS NULL AND d.answer_text IS NOT NULL
    JOIN fleet.artifacts f ON f.turn_id = d.id AND f.run_fence = d.run_fence
        AND f.run_id = r.id AND f.slot = $4 AND f.workspace_id = d.workspace_id AND f.fleet_id = d.fleet_id
    WHERE r.id = $1 AND r.runner_id = $2 AND r.fencing_token = $3 AND r.cancel_requested_at IS NULL
        AND r.settled_at IS NOT NULL
    FOR UPDATE OF f
),
clock AS MATERIALIZED (
    SELECT clock_timestamp() AS at FROM target LIMIT 1
),
judged AS MATERIALIZED (
    SELECT t.id,
           t.received_bytes,
           t.ready,
           t.interrupted,
           t.cancelled,
           COALESCE(t.expires_at <= c.at, FALSE) AS expired
    FROM target t
    CROSS JOIN clock c
),
updated AS (
    UPDATE fleet.artifacts f
    SET interrupted_at = now(), updated_at = now()
    FROM judged j
    WHERE f.id = j.id
      AND NOT j.ready
      AND NOT j.cancelled
      AND NOT j.expired
      AND NOT j.interrupted
    RETURNING f.id
)
SELECT FALSE AS preparing,
       j.received_bytes,
       j.ready,
       (j.interrupted OR EXISTS (SELECT 1 FROM updated)) AS interrupted,
       j.cancelled,
       j.expired
FROM judged j
