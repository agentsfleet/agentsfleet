SELECT fleet_id, workspace_id
FROM loops.runs
WHERE id = $1 AND runner_id = $2
