-- A fleet Stop's holds, taken before `stop_turn.sql` in the same transaction.
--
-- $1 fleet · $2 workspace
SELECT s.id FROM loops.threads s
WHERE s.fleet_id = (
  SELECT f.id FROM fleet.fleets f
  WHERE f.id = $1 AND f.workspace_id = $2
  FOR KEY SHARE
)
ORDER BY s.id
FOR NO KEY UPDATE OF s
