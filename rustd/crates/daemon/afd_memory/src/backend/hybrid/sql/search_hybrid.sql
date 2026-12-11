WITH vec AS (
    SELECT id,
           row_number() OVER (ORDER BY embedding <=> $4::text::public.vector, id) AS r
      FROM memory.entries
     WHERE embedding IS NOT NULL
       AND (
           fleet_id = $1
           OR ($3 AND workspace_id = $2 AND workspace_visible)
       )
     ORDER BY embedding <=> $4::text::public.vector, id
     LIMIT $5
),
fts AS (
    SELECT id,
           row_number() OVER (
               ORDER BY ts_rank_cd(tsv, websearch_to_tsquery('simple', $6)) DESC, id
           ) AS r
      FROM memory.entries
     WHERE tsv IS NOT NULL
       AND tsv @@ websearch_to_tsquery('simple', $6)
       AND (
           fleet_id = $1
           OR ($3 AND workspace_id = $2 AND workspace_visible)
       )
     ORDER BY ts_rank_cd(tsv, websearch_to_tsquery('simple', $6)) DESC, id
     LIMIT $5
)
SELECT e.key,
       e.content,
       e.fleet_id,
       e.workspace_visible,
       (COALESCE(1.0 / (60.0 + vec.r), 0.0) + COALESCE(1.0 / (60.0 + fts.r), 0.0))::double precision AS score
  FROM memory.entries e
  LEFT JOIN vec ON vec.id = e.id
  LEFT JOIN fts ON fts.id = e.id
 WHERE vec.id IS NOT NULL OR fts.id IS NOT NULL
 ORDER BY score DESC, e.updated_at DESC, e.id DESC
 LIMIT $7
