WITH confirmed AS (
    UPDATE fleet.task_commits
    SET status = $3, commit_oid = $2, updated_at = now()
    WHERE id = $1 AND status IN ($4, $5)
    RETURNING durable_task_id, ordinal, expected_head, tested_tree
)
UPDATE fleet.tasks t
SET confirmed_commit_sequence = GREATEST(t.confirmed_commit_sequence, c.ordinal),
    target = CASE WHEN t.target->>'head' = c.expected_head
        THEN jsonb_set(jsonb_set(t.target, '{head}', to_jsonb($2::text)), '{tree}', to_jsonb(c.tested_tree))
        ELSE t.target END,
    resource_version = t.resource_version + 1,
    updated_at = now()
FROM confirmed c
WHERE t.id = c.durable_task_id
RETURNING t.resource_version
