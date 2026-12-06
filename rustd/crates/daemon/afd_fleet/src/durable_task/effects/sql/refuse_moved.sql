WITH refused AS (
    UPDATE fleet.durable_task_effects
    SET status = $2, updated_at = now()
    WHERE id = $1 AND status = $3
    RETURNING durable_task_id, expected_head
)
UPDATE fleet.durable_tasks t
SET target = CASE WHEN t.target->>'head' = r.expected_head
        THEN jsonb_set(jsonb_set(t.target, '{head}', to_jsonb($4::text)), '{tree}', to_jsonb($5::text))
        ELSE t.target END,
    resource_version = CASE WHEN t.target->>'head' = r.expected_head
        THEN t.resource_version + 1
        ELSE t.resource_version END,
    updated_at = now()
FROM refused r
WHERE t.id = r.durable_task_id
