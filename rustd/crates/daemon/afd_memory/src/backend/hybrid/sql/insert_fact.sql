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
VALUES (
    $1,
    $2,
    $3,
    $4,
    $5,
    $6,
    $7,
    $8::text::public.vector,
    $9,
    to_tsvector('simple', $4 || ' ' || $5),
    $10,
    $10
)
ON CONFLICT (fleet_id, key) DO UPDATE
  SET content = EXCLUDED.content,
      workspace_visible = EXCLUDED.workspace_visible,
      embedding = EXCLUDED.embedding,
      content_hash = EXCLUDED.content_hash,
      tsv = EXCLUDED.tsv,
      updated_at = EXCLUDED.updated_at
