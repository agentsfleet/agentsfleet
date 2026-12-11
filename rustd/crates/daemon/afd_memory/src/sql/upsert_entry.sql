INSERT INTO memory.entries
  (id, key, content, category, fleet_id, workspace_id, workspace_visible, tsv, created_at, updated_at)
SELECT u.id,
       u.key,
       u.content,
       u.category,
       $5,
       $6,
       u.workspace_visible,
       to_tsvector('simple', u.key || ' ' || u.content),
       $8,
       $8
FROM UNNEST($1::uuid[], $2::text[], $3::text[], $4::text[], $7::boolean[])
  AS u(id, key, content, category, workspace_visible)
ON CONFLICT (fleet_id, key) DO UPDATE
  SET content = EXCLUDED.content,
      category = EXCLUDED.category,
      workspace_visible = EXCLUDED.workspace_visible,
      tsv = EXCLUDED.tsv,
      updated_at = EXCLUDED.updated_at
