-- Locks the owning fleet (`FOR KEY SHARE`) before `WriteFence::holds`
-- (`loops.runs FOR SHARE`), enforcing `fleet.fleets -> loops.runs` on trigger writes.
--
-- $1 fleet_id · $2 workspace_id
SELECT id
FROM fleet.fleets
WHERE id = $1
  AND workspace_id = $2
FOR KEY SHARE
