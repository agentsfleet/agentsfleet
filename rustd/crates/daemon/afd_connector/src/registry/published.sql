SELECT c.provider, v.manifest || jsonb_build_object('id', c.provider) AS manifest
FROM connector.catalogue c
JOIN connector.provider_versions v USING (provider, revision)
WHERE $1::text IS NULL OR c.provider = $1
ORDER BY c.provider
