SELECT producer_key FROM (
    SELECT producer_key FROM loops.inbox
     WHERE workspace_id = $1 AND fleet_id = $2 AND id = $3 AND producer = $4
    UNION ALL
    SELECT producer_key FROM loops.messages
     WHERE workspace_id = $1 AND fleet_id = $2 AND id = $3 AND producer = $4
) found
LIMIT 1
