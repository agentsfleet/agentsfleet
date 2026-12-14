SELECT producer_key FROM (
    SELECT producer_key FROM loops.active_turns
     WHERE workspace_id = $1 AND fleet_id = $2 AND id = $3 AND producer = $4
    UNION ALL
    SELECT producer_key FROM loops.done_turns
     WHERE workspace_id = $1 AND fleet_id = $2 AND id = $3 AND producer = $4
) found
LIMIT 1
