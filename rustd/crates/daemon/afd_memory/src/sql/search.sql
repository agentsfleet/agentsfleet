SELECT u.fleet_id, u.key, u.content, u.category, u.workspace_visible, u.created_at, u.updated_at
FROM (
    (
        SELECT 0 AS bucket,
               (key ILIKE $3 ESCAPE '\') AS key_match,
               id,
               fleet_id,
               key,
               content,
               category,
               workspace_visible,
               created_at,
               updated_at
        FROM memory.entries
        WHERE fleet_id = $1
          AND workspace_id = $2
          AND (key ILIKE $3 ESCAPE '\' OR content ILIKE $3 ESCAPE '\')
        ORDER BY (key ILIKE $3 ESCAPE '\') DESC, updated_at DESC, id DESC
        LIMIT $4
    )
    UNION ALL
    (
        SELECT 1 AS bucket,
               (key ILIKE $3 ESCAPE '\') AS key_match,
               id,
               fleet_id,
               key,
               content,
               category,
               workspace_visible,
               created_at,
               updated_at
        FROM memory.entries
        WHERE $5::boolean
          AND workspace_id = $2
          AND workspace_visible
          AND fleet_id <> $1
          AND (key ILIKE $3 ESCAPE '\' OR content ILIKE $3 ESCAPE '\')
        ORDER BY (key ILIKE $3 ESCAPE '\') DESC, updated_at DESC, id DESC
        LIMIT $4
    )
) u
ORDER BY u.bucket ASC, u.key_match DESC, u.updated_at DESC, u.id DESC
