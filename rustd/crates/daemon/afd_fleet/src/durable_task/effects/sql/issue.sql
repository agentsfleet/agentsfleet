WITH issued AS (
    UPDATE fleet.task_commits
    SET status = $2, updated_at = now()
    WHERE id = $1 AND status = $3 AND issuance_expires_at > clock_timestamp()
    RETURNING durable_task_id
)
UPDATE fleet.tasks t
SET used_commits = t.used_commits + 1,
    resource_version = t.resource_version + 1,
    updated_at = now()
FROM issued i
WHERE t.id = i.durable_task_id
