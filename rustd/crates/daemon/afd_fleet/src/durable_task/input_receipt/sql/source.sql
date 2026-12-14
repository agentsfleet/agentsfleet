WITH locked_inbox AS MATERIALIZED (
    SELECT id FROM loops.active_turns
    WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3 AND interpreted_at IS NOT NULL
    FOR UPDATE
)
SELECT id FROM locked_inbox
UNION ALL
SELECT id FROM loops.done_turns
WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3 AND interpreted_at IS NOT NULL
  AND NOT EXISTS (SELECT 1 FROM locked_inbox)
