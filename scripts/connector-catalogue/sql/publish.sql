WITH versions AS (
    INSERT INTO connector.provider_versions (provider, revision, manifest, created_at)
    SELECT item->>'id', encode(sha256(convert_to(item::text, 'UTF8')), 'hex'), item - 'id', now()
    FROM jsonb_array_elements($1::jsonb) item
    ON CONFLICT DO NOTHING
)
INSERT INTO connector.catalogue (provider, revision, generation, created_at, updated_at)
SELECT item->>'id', encode(sha256(convert_to(item::text, 'UTF8')), 'hex'), $2::bigint, now(), now()
FROM jsonb_array_elements($1::jsonb) item
ON CONFLICT (provider) DO UPDATE SET revision = EXCLUDED.revision,
    generation = EXCLUDED.generation, updated_at = EXCLUDED.updated_at
