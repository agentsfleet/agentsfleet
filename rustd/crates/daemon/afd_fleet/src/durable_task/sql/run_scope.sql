SELECT fleet_id, workspace_id
FROM exec.attempts
WHERE id = $1 AND runner_id = $2
