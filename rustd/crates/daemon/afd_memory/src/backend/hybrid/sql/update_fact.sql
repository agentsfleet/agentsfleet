UPDATE memory.entries AS e
   SET content = batch.row_content,
       workspace_visible = batch.row_shared,
       embedding = batch.row_embedding::public.vector,
       content_hash = batch.row_hash,
       tsv = to_tsvector('simple', e.key || ' ' || batch.row_content),
       updated_at = $8
  FROM UNNEST(
      $1::uuid[],
      $4::text[],
      $5::boolean[],
      $6::text[],
      $7::text[]
  ) AS batch(row_id, row_content, row_shared, row_embedding, row_hash)
 WHERE e.id = batch.row_id
   AND e.fleet_id = $2
   AND e.workspace_id = $3
   AND e.updated_at <= $8
