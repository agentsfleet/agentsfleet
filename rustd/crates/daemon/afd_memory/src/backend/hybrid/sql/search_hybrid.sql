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
),
ranked AS (
    SELECT COALESCE(vec.id, fts.id) AS id,
           (COALESCE(1.0 / (60.0 + vec.r), 0.0) + COALESCE(1.0 / (60.0 + fts.r), 0.0))::double precision AS score
      FROM vec
      FULL OUTER JOIN fts ON fts.id = vec.id
)
SELECT e.key,
       e.content,
       e.fleet_id,
       e.workspace_visible,
       r.score
  FROM ranked r
  JOIN memory.entries e ON e.id = r.id
 ORDER BY r.score DESC, e.updated_at DESC, e.id DESC
 LIMIT $7
