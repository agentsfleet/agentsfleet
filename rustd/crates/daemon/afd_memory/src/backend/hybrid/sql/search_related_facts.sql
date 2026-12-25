WITH vec AS (
    SELECT id,
           row_number() OVER (ORDER BY embedding <=> $4::text::public.vector) AS r
      FROM memory.entries
     WHERE fleet_id = $1
       AND workspace_id = $2
       AND category = $3
       AND embedding IS NOT NULL
     ORDER BY embedding <=> $4::text::public.vector
     LIMIT $6
),
fts AS (
    SELECT id,
           row_number() OVER (
               ORDER BY ts_rank_cd(tsv, websearch_to_tsquery('simple', $5)) DESC, id
           ) AS r
      FROM memory.entries
     WHERE fleet_id = $1
       AND workspace_id = $2
       AND category = $3
       AND tsv IS NOT NULL
       AND tsv @@ websearch_to_tsquery('simple', $5)
     ORDER BY ts_rank_cd(tsv, websearch_to_tsquery('simple', $5)) DESC, id
     LIMIT $6
),
ranked AS (
    SELECT COALESCE(vec.id, fts.id) AS id,
           (COALESCE(1.0 / (60.0 + vec.r), 0.0) + COALESCE(1.0 / (60.0 + fts.r), 0.0))::double precision AS score
      FROM vec
      FULL OUTER JOIN fts ON fts.id = vec.id
)
SELECT e.id, e.content, e.updated_at
  FROM ranked r
  JOIN memory.entries e ON e.id = r.id
 ORDER BY r.score DESC, e.updated_at DESC, e.id DESC
 LIMIT $7
