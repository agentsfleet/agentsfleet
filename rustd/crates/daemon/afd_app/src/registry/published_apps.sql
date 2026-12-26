SELECT provider, manifest
FROM app.catalog
WHERE $1::text IS NULL OR provider = $1
ORDER BY provider
