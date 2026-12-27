SELECT (
    SELECT count(*)
    FROM loops.runs l
    WHERE l.runner_id = r.id
)
FROM runner.runners r
WHERE r.id = $1
