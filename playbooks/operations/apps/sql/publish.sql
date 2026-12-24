INSERT INTO connector.apps AS published (provider, manifest, created_at, updated_at)
SELECT item->>'id', item - 'id', now(), now()
FROM jsonb_array_elements($1::jsonb) AS item
ON CONFLICT (provider) DO UPDATE
SET manifest = EXCLUDED.manifest, updated_at = EXCLUDED.updated_at
WHERE published.manifest <> EXCLUDED.manifest
