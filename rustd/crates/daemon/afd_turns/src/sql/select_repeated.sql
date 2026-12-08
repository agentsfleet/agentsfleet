SELECT id, digest, fleet, created_at
FROM (
    SELECT id, payload_digest AS digest, fleet_id AS fleet, created_at
    FROM exec.inbox
    WHERE producer = $1 AND producer_key = $2
    UNION ALL
    SELECT id, payload_digest AS digest, fleet_id AS fleet, created_at
    FROM exec.messages
    WHERE producer = $1 AND producer_key = $2
) found
LIMIT 1
