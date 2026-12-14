SELECT reply_provider, reply_address
FROM (
    SELECT reply_provider, reply_address
    FROM loops.active_turns
    WHERE fleet_id = $1 AND id = $2 AND reply_provider IS NOT NULL
    UNION ALL
    SELECT reply_provider, reply_address
    FROM loops.done_turns
    WHERE fleet_id = $1 AND id = $2 AND reply_provider IS NOT NULL
) found
LIMIT 1
