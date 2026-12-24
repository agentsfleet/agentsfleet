INSERT INTO connector.apps (provider, manifest, created_at, updated_at)
SELECT $1::jsonb->>'id', $1::jsonb - 'id', now(), now()
ON CONFLICT (provider) DO UPDATE
SET manifest = EXCLUDED.manifest, updated_at = EXCLUDED.updated_at
