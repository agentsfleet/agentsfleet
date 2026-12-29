-- Resolves the run's fleet and locks only `fleet.fleets` (`FOR NO KEY UPDATE OF f`),
-- without locking `loops.runs`, preserving the daemon-wide lock order
-- `fleet.fleets -> loops.threads -> loops.runs`.
--
-- $1 run · $2 runner
SELECT f.id, f.workspace_id, f.memory_reads_workspace, f.memory_publishes_workspace
FROM fleet.fleets f
WHERE f.id = (
    SELECT r.fleet_id
    FROM loops.runs r
    WHERE r.id = $1 AND r.runner_id = $2
)
FOR NO KEY UPDATE OF f
