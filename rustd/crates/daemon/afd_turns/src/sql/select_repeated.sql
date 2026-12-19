SELECT id, digest, fleet, created_at
FROM (
    SELECT id, payload_digest AS digest, fleet_id AS fleet, created_at
    FROM loops.active_turns
    WHERE producer = $1 AND producer_key = $2
      AND ($3::uuid IS NULL OR workspace_id = $3)
    UNION ALL
    SELECT id, payload_digest AS digest, fleet_id AS fleet, created_at
    FROM loops.done_turns
    WHERE producer = $1 AND producer_key = $2
      AND ($3::uuid IS NULL OR workspace_id = $3)
) found
LIMIT 1
