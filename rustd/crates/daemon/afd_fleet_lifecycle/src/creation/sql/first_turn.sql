-- The turn a create wrote, by the key it admitted the message under.
--
-- $1 fleet · $2 producer · $3 producer key · $4 workspace
SELECT id FROM (
    SELECT id FROM loops.active_turns
     WHERE fleet_id = $1 AND producer = $2 AND producer_key = $3 AND workspace_id = $4
    UNION ALL
    SELECT id FROM loops.done_turns
     WHERE fleet_id = $1 AND producer = $2 AND producer_key = $3 AND workspace_id = $4
) found
LIMIT 1
