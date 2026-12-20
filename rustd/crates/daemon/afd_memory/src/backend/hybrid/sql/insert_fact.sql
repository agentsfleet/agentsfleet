INSERT INTO memory.entries (
    id,
    fleet_id,
    workspace_id,
    key,
    content,
    category,
    workspace_visible,
    embedding,
    content_hash,
    tsv,
    created_at,
    updated_at
)
SELECT
    row_id,
    $2,
    $3,
    row_key,
    row_content,
    $6,
    row_shared,
    row_embedding::public.vector,
    row_hash,
    to_tsvector('simple', row_key || ' ' || row_content),
    $10,
    $10
FROM UNNEST(
    $1::uuid[],
    $4::text[],
    $5::text[],
    $7::boolean[],
    $8::text[],
    $9::text[]
) AS batch(row_id, row_key, row_content, row_shared, row_embedding, row_hash)
ON CONFLICT (fleet_id, key) DO UPDATE
  SET content = EXCLUDED.content,
      workspace_visible = EXCLUDED.workspace_visible,
      embedding = EXCLUDED.embedding,
      content_hash = EXCLUDED.content_hash,
      tsv = EXCLUDED.tsv,
      updated_at = EXCLUDED.updated_at
