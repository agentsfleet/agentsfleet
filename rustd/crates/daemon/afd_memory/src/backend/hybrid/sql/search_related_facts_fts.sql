SELECT id, content, updated_at
  FROM memory.entries
 WHERE fleet_id = $1
   AND workspace_id = $2
   AND category = $3
   AND tsv IS NOT NULL
   AND tsv @@ websearch_to_tsquery('simple', $4)
 ORDER BY ts_rank_cd(tsv, websearch_to_tsquery('simple', $4)) DESC, updated_at DESC, id DESC
 LIMIT $5
