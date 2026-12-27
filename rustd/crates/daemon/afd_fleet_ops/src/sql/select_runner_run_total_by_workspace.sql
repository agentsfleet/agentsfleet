SELECT (
    SELECT count(*)
    FROM loops.runs l
    WHERE l.runner_id = r.id
      AND l.workspace_id = $2
)
FROM runner.runners r
WHERE r.id = $1
