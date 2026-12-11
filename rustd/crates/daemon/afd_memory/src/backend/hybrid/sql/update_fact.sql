UPDATE memory.entries
   SET content = $4,
       workspace_visible = $5,
       embedding = $6::text::public.vector,
       content_hash = $7,
       tsv = to_tsvector('simple', key || ' ' || $4),
       updated_at = $8
 WHERE id = $1
   AND fleet_id = $2
   AND workspace_id = $3
