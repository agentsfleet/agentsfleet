SELECT v.manifest || jsonb_build_object('id', c.provider) AS manifest, c.generation::text AS generation
FROM connector.catalogue c JOIN connector.provider_versions v USING (provider, revision)
ORDER BY c.provider
