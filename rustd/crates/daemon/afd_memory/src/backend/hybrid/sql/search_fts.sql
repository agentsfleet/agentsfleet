SELECT e.key,
       e.content,
       e.fleet_id,
       e.workspace_visible,
       ts_rank_cd(e.tsv, websearch_to_tsquery('simple', $4))::double precision AS score
  FROM memory.entries e
 WHERE e.tsv IS NOT NULL
   AND e.tsv @@ websearch_to_tsquery('simple', $4)
   AND (
       e.fleet_id = $1
       OR ($3 AND e.workspace_id = $2 AND e.workspace_visible)
   )
 ORDER BY score DESC, e.updated_at DESC, e.id DESC
 LIMIT $5
