-- Locks every thread owned by `$1` in workspace `$2` in ascending primary-key order before
-- cancelling or deleting active `loops.runs`, preserving the global
-- `fleet.fleets -> loops.threads -> loops.runs` lock DAG during fleet deletion.
SELECT id
FROM loops.threads
WHERE fleet_id = $1 AND workspace_id = $2
ORDER BY id ASC
FOR UPDATE
