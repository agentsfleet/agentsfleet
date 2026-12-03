-- One page, after $4, of the objects checkpoint $1, a generation its pages are a delta through,
-- or its retained base $2 names.
-- Each owner is paged on its own, so the cursor and the limit bound every index walk: the
-- first $5 of a union lie within the first $5 of each of its branches.
WITH RECURSIVE chain (id) AS (
    SELECT $1::uuid
    UNION ALL
    SELECT c.parent_checkpoint_id
    FROM runner.checkpoints c JOIN chain ON c.id = chain.id
    WHERE c.parent_checkpoint_id IS NOT NULL
)
SELECT refs.checkpoint_object_id
FROM (
    SELECT page.checkpoint_object_id
    FROM chain
    CROSS JOIN LATERAL (
        SELECT r.checkpoint_object_id FROM runner.checkpoint_object_refs r
        WHERE r.checkpoint_id = chain.id AND r.workspace_id = $3
          AND r.checkpoint_object_id > COALESCE($4::uuid, UUID '00000000-0000-0000-0000-000000000000')
        ORDER BY r.checkpoint_object_id LIMIT $5
    ) page
    UNION
    (SELECT r.checkpoint_object_id FROM runner.checkpoint_object_refs r
     WHERE r.checkpoint_base_id = $2 AND r.workspace_id = $3
       AND r.checkpoint_object_id > COALESCE($4::uuid, UUID '00000000-0000-0000-0000-000000000000')
     ORDER BY r.checkpoint_object_id LIMIT $5)
) refs ORDER BY refs.checkpoint_object_id LIMIT $5
